//! Edge welds: the display body of one weld laid over the flush ends of plates standing side by
//! side ([`edge_weld`]), and where it sits on the plates the user picked ([`edge_weld_on`]) or along
//! a flush joint found between two plates ([`edge_weld_found`]).
//! Flanged butt and flanged corner joints are edge welds too (Q170; AWS A2.4 gives them the edge
//! weld symbol): the cap sits on the flange tips, the same build.
//!
//! SolidCraft's own, as [`crate::weld_spot`] is: every measurement and every body is a kernel call;
//! this module adds the weld's rules and sizes. The `weld.edge` command and its storage come with
//! #15131.
//!
//! # The geometry
//!
//! The path lies on the plates' end faces, along the joint, a line or a chain of lines and arcs as
//! a seam's ([`crate::weld_seam`]); `normal` points out of the end faces. Across the path the cap
//! spans the whole stack, from `across[0]` to `across[1]`, offsets to the path's left (about the
//! normal). A convex cap is a circular segment rising `height` in its middle (Q40; a new weld opens
//! at a quarter of the stack's width, Q169); a flush one is a mark [`FLUSH_MARK`] thick (Q169, as
//! the groove's seam mark). The section is extruded along a line and turned about an arc's centre;
//! at a corner of the path each piece's outer side runs on to the corner's mitre, so the cap
//! follows the material and covers the plates' square corner, or, asked to wrap ([`EdgeCorner`]),
//! the section is turned about the corner on its outer side; the pieces' inner sides meet at the
//! mitre. Legs on faces either side of a fold of the parts
//! ([`edge_weld_folded`]) flow round an outside fold, the section turned about the fold's edge, and
//! stop at the mitre in an inside fold. A concave face dips `depth` in its middle: the cap stands [`FLUSH_MARK`] thick
//! there and `depth` more at its toes, so the dip shows above the ends (the parts are not cut).
//! A crowned face ([`EdgeFace::Crowned`]) takes its height and its bulge or dip apart: its sides
//! stand as high as the height less a bulge, or it dips below its full height at the toes.
//! Display only: the parts are never changed.
//!
//! # Ends and sides
//!
//! Each end of the path is square, tapered or rounded ([`EdgeEnd`], [`edge_weld_shaped`]), as a
//! fillet's span ends: a taper is a 45° ramp down to the end, as long as the cap is high; a rounded
//! end falls on a quarter round as long as the cap is high. Both keep the cap's whole width to the
//! end, so the weld covers its edge to the end. A shaped end needs a piece at that end at
//! least as long as the shape; on an arc it falls straight back from the end, not round it. Along a found flush joint the weld is laid on the arrow side
//! (the faces the joint was found on), the other side (each plate's far end, read with a ray back
//! through it) or both ([`EdgeSide`], [`edge_weld_found_as`]).
//!
//! # Where it sits
//!
//! [`edge_weld_on`] reads the stack from the plates: each plate's end face must be flat and face the
//! same way as the first one's; a ray across the stack just below the ends, at the start of every
//! piece and at the path's end, reads where each plate lies; rays down at both sides of each
//! plate's width read where its end lies. The tolerances are the edge rows of
//! [`crate::weld_tolerance`] (Q190): within each the weld counts as perfect; past it the weld is
//! built where a sensible one exists, with a notice. Ends apart (one standing proud, or tilted):
//! the cap stands on the lowest end and fills the step, cut away where it would run into a plate,
//! while the step is less than the cap's height; a higher step is refused. A gap between plates is
//! bridged while it is less than the cap's height. A flat or concave face is a mark with no height
//! of its own: it bridges what the cap a new weld opens with would ([`proposed_height`]), its foot
//! filled down to the lowest end, as every face's is over a step within the tolerance. Plates reaching into each other, ends leaning
//! and a stack whose width changes along the path (each piece takes the width at its start) give a
//! notice. Past the standard's own limit for a proud end the notice names it (Q135). Where the
//! plates come to a point at an end of a piece (a mitre's outside corner, a sheet's sharp corner)
//! nothing is wide there: the stack is read at the piece's other end, or half way along it.

use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_3, PI};

use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::bead::End;
use solidcraft_kernel::curves as curve;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp, KernelError, affine};

use crate::weld::WeldSettings;
use crate::weld_joints::{FoundJoint, JointKind};
use crate::weld_seam::{Laid, SeamNotice, SeamPiece, SeamRefusal, Turn, add, corners, lay, scale, sub};
use crate::weld_spot::positive;
use crate::weld_tolerance::{Deviation, Joint, Level, Sizes};

mod round;
mod stack;

pub(crate) use round::{lies_flat, round_joints};
pub(crate) use stack::{sheet_at, stack_weld};

mod ring;

pub(crate) use ring::ring_weld;

/// How thick a flush edge weld's mark is (Q169, the groove's seam mark, Q98).
pub const FLUSH_MARK: f64 = 0.2;

/// Why an edge weld is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum EdgeRefusal {
    /// Input the weld cannot take: a size, point, normal or tolerance out of range, or sizes the
    /// model cannot hold.
    #[error("{0}")]
    Invalid(&'static str),
    /// The path is refused, in the seam's words.
    #[error(transparent)]
    Path(#[from] SeamRefusal),
    /// Fewer than two plates.
    #[error("an edge weld joins at least two plates")]
    OnePlate,
    /// The end face of plate `plate` is not flat.
    #[error("the end face of plate {plate} is not flat")]
    EndNotFlat { plate: usize },
    /// The end face of plate `plate` faces away from the first plate's (they cannot share a cap).
    #[error("the end face of plate {plate} faces away from the first plate's: the ends must lie side by side")]
    EndNotSquare { plate: usize },
    /// The ray across the stack does not cross plate `plate`: it does not stand beside the others
    /// somewhere along the path.
    #[error("plate {plate} does not stand beside the others all along the edge weld")]
    NotAlongside { plate: usize },
    /// The plates' ends lie `step` apart: more than the cap's height can fill.
    #[error("the plates' ends lie {step:.2} mm apart, more than the cap fills: weld it as a fillet, or trim the plates level")]
    EndsApart { step: f64 },
    /// Two plates stand `gap` apart: more than the cap bridges.
    #[error("two plates stand {gap:.2} mm apart, more than the cap bridges: close the gap to at most {fits:.2} mm")]
    GapTooWide { gap: f64, fits: f64 },
    /// The other side was asked for, and plate `plate` has no flat far end facing away from its
    /// end at the joint.
    #[error("plate {plate} has no flat far end behind the joint: this edge weld has no other side")]
    NoOtherSide { plate: usize },
    /// The face bulges or dips `crown`, more than its height leaves room for (`fits`): a convex
    /// face's toes would sink below the ends, a concave face's middle below the [`FLUSH_MARK`] mark.
    #[error("an edge weld face that bulges or dips {crown} is more than its height leaves room for: make it at most {fits}")]
    CrownTooLarge { crown: f64, fits: f64 },
    /// A concave face `depth` deep on a cap whose half width is `fits`: its arc would cross the
    /// cap's sides.
    #[error("a concave edge weld {depth} deep is more than half its width: make it at most {fits} deep")]
    ConcaveTooDeep { depth: f64, fits: f64 },
    /// The cap was asked `width` wide: no wider than the gap `gap` between the plates it joins.
    #[error("an edge weld {width} wide does not reach across the {gap} gap between the plates: make it wider")]
    NarrowerThanGap { width: f64, gap: f64 },
    /// The cap was asked narrower than the stack, and the joint it lies on moves `by` across it
    /// along piece `piece` of the path: a straight cap would leave the joint.
    #[error(
        "an edge weld narrowed to {width} would leave the joint, which moves {by} across the plates along piece {piece} of the path: span the stack or weld each stretch apart"
    )]
    JointMoves { width: f64, by: f64, piece: usize },
    /// A tapered or rounded end needs `needs` of path at that end; the path has `has` (round an arc,
    /// straight back from its end at the cap's inner toe).
    #[error("a tapered or rounded end needs {needs} of path at that end, and has {has}: square that end or lengthen the weld")]
    EndTooShort { needs: f64, has: f64 },
    /// An arc of the path turns tighter than the cap reaches across: the cap would cross its centre.
    #[error("arc {piece} of the edge weld turns tighter than the cap is wide")]
    ArcTighterThanCap { piece: usize },
    /// The kernel refused a profile's body, in its words.
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    /// A curve call the kernel refused, in its words.
    #[error(transparent)]
    Curve(#[from] curve::CurveRefused),
    /// A kernel call on a body failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
}

type Result<T> = std::result::Result<T, EdgeRefusal>;

fn bad<T>(why: &'static str) -> Result<T> {
    Err(EdgeRefusal::Invalid(why))
}

/// An edge weld's face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgeFace {
    /// A circular segment rising `height` in its middle (the default, Q40).
    Convex { height: f64 },
    /// Flush with the ends: a mark [`FLUSH_MARK`] thick.
    Flush,
    /// A circular segment dipping `depth` in its middle: [`FLUSH_MARK`] thick there, `depth` more
    /// at the toes.
    Concave { depth: f64 },
    /// `height` at its highest, its toes running out smoothly over the parts (ISO 2553:2019 Table 3 No. 4).
    /// `overlap`: how much farther out they lie than a convex cap's, where the cap's width is not asked
    /// ([`crate::weld_tab_slot`]).
    Blended { height: f64, overlap: f64 },
    /// `height` at its highest (the middle when it bulges, the toes when it dips), the face rising
    /// `crown` above its toes in the middle (`crown` > 0, convex) or dipping `-crown` below them
    /// (`crown` < 0, concave); flat-topped at `crown` 0. [`EdgeFace::Convex`] is `crown` =
    /// `height`; [`EdgeFace::Concave`] is `height` = `depth` + [`FLUSH_MARK`], `crown` = −`depth`.
    Crowned { height: f64, crown: f64 },
}

/// How one end of an edge weld is shaped ([`edge_weld_shaped`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EdgeEnd {
    /// Cut off square to the path.
    #[default]
    Square,
    /// A 45° ramp down to the end, as long as the cap is high.
    Taper,
    /// A quarter round down to the end, as long as the cap is high, the cap's whole width to the end.
    Round,
}

/// Which side of a found flush joint an edge weld is laid on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EdgeSide {
    /// On the faces the joint was found on.
    #[default]
    Arrow,
    /// On each plate's far end, behind the joint.
    Other,
    /// One weld on each.
    Both,
}

/// How an edge weld's cap turns a corner of its path ([`edge_weld_cornered`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum EdgeCorner {
    /// The cap follows the material: the pieces' outer sides run on to the corner's mitre, so the
    /// cap covers the plates' square corner and comes to a point there (the default).
    #[default]
    Material,
    /// The section turned about the corner on its outer side: the cap wraps round it, leaving the
    /// plates' square corner bare.
    Wrap,
    /// The whole section turned about the point where the pieces' inner toes meet, as a flat bar
    /// bent round its inner edge: the cap's outside rounds the corner in an arc as wide as the cap,
    /// rounder than the wrap's (an arc about the path's corner). Over a fold of the parts
    /// ([`edge_welds_joined`]) it turns as [`EdgeCorner::Wrap`] does.
    Round,
}

/// The sharpest corner an edge weld mitres without being clicked: 60 degrees (here in radians) between its two
/// lines, not the turn from one to the next. There the point lies as far from the corner as the weld is wide;
/// in a sharper corner it runs out farther. A number AlexanderMech accepted (22 Dec 2026), not from a standard.
pub const SHARPEST_MITRE: f64 = FRAC_PI_3;

/// Whether a path that turns by `turn` radians makes a corner sharper than [`SHARPEST_MITRE`]: by more than the
/// angle within which two lines are one direction, so 60 degrees drawn is no less in spite of rounding.
pub(crate) fn sharp_turn(turn: f64) -> bool {
    turn.abs() > PI - SHARPEST_MITRE + cad_geom::affine::PARALLEL_ANGLE
}

/// How an edge weld's cap turns each corner of its path: `all` of them, but those `at` a point
/// turned on their own (pg2 W2, clicked in the Weld panel's preview).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EdgeCorners {
    pub all: EdgeCorner,
    pub at: Vec<([f64; 3], EdgeCorner)>,
    /// Whether a corner that only `all` mitres is wrapped where it is sharper than [`SHARPEST_MITRE`].
    pub wrap_sharp: bool,
}

impl EdgeCorners {
    /// How the corner at `point` turns.
    pub fn of(&self, point: [f64; 3]) -> EdgeCorner {
        self.clicked(point).unwrap_or(self.all)
    }

    /// How the corner at `point` was asked to turn on its own.
    fn clicked(&self, point: [f64; 3]) -> Option<EdgeCorner> {
        let same = |p: &[f64; 3]| (0..3).all(|k| (p[k] - point[k]).abs() <= crate::weld_build::CORNER_SAME_MM);
        self.at.iter().find(|(p, _)| same(p)).map(|&(_, corner)| corner)
    }

    /// Whether the corner at `point` is mitred by `all` alone, nobody having clicked it.
    pub(crate) fn mitred_unasked(&self, point: [f64; 3]) -> bool {
        self.all == EdgeCorner::Material && self.clicked(point).is_none()
    }

    /// How the corner at `point` is built, where the path turns by `turn` radians: as [`EdgeCorners::of`]
    /// says, but for a mitre too sharp to be one unasked ([`EdgeCorners::wrap_sharp`]).
    pub(crate) fn built(&self, point: [f64; 3], turn: f64) -> EdgeCorner {
        if self.wrap_sharp && sharp_turn(turn) && self.mitred_unasked(point) { EdgeCorner::Wrap } else { self.of(point) }
    }
}

impl From<EdgeCorner> for EdgeCorners {
    fn from(all: EdgeCorner) -> Self {
        Self { all, at: Vec::new(), wrap_sharp: false }
    }
}

/// What the user asked of an edge weld along a found joint ([`edge_weld_found_as`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdgeAsked {
    /// The face; `None` opens a convex cap at [`proposed_height`].
    pub face: Option<EdgeFace>,
    /// The path's start and end.
    pub ends: [EdgeEnd; 2],
    pub side: EdgeSide,
    /// The cap's width across the joint; `None` spans the whole stack.
    pub width: Option<f64>,
    /// With no width set: each plate melted at most [`EDGE_MELT`] in from the joint, not across
    /// its whole width (the weld tool's default, pg2 12 Dec). Where that would refuse, the stack.
    pub melt: bool,
}

/// How far an edge weld's cap reaches into each plate from the joint when no width is set (mm,
/// [`EdgeAsked::melt`]): ISO 9692-1:2004 Table 1 ref. 1.1 gives edge (raised-edge) preparations for
/// sheets up to 2 mm, melted whole (ISO 2553:2019 5.4.3). Thinner sheets are spanned whole as
/// before, so two 1.5 mm sheets take a 3 mm cap; a thicker plate takes 2 mm of its edge.
pub const EDGE_MELT: f64 = 2.0;

/// The cap height a new convex edge weld opens with: a quarter of the stack's width (Q169).
pub fn proposed_height(width: f64) -> f64 {
    width / 4.0
}

/// One edge weld.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeWeld {
    /// Where the path starts, on the plane the cap stands on.
    pub start: [f64; 3],
    /// The path, piece by piece, on that plane.
    pub path: Vec<SeamPiece>,
    /// The ends' normal, out of the plates (need not be unit).
    pub normal: [f64; 3],
    /// Where the cap's toes sit: offsets to the path's left about `normal`, `[lo, hi]` with `lo <
    /// hi`; one for the whole path, or one per piece (the stack read at each piece's start).
    pub across: Vec<[f64; 2]>,
    pub face: EdgeFace,
}

/// Something about an edge weld the user should know, though it builds.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum EdgeNotice {
    /// The path turns a corner (the seam's notice), and how the cap was built round it.
    Path(SeamNotice, EdgeCorner),
    /// The plates' ends lie `by` apart; the cap stands on the lowest and fills the step. `outside`
    /// names the standard whose limit the step passes.
    Step {
        by: f64,
        #[serde(deserialize_with = "crate::weld_build::fixed_or_none")]
        outside: Option<crate::weld_build::Fixed>,
    },
    /// Two plates stand `by` apart; the cap bridges the gap.
    Gap { by: f64 },
    /// Two plates reach `by` into each other.
    Overlap { by: f64 },
    /// An end leans `degrees` off the first plate's; the cap meets each end where it is.
    Tilt { degrees: f64 },
    /// The stack's width changes by up to `by` along the path; each piece takes the width at its start.
    Drift { by: f64 },
    /// The cap was asked `asked` wide, wider than the plates' stack: it spans the stack, `spans` wide.
    Wider { asked: f64, spans: f64 },
    /// The weld metal thickness `s` asked, `asked`, leaves no depth to draw in the plates under a face `height` high.
    Shallow { asked: f64, height: f64 },
    /// The cap turns a corner of the path at `at`, built as `corner`: the Weld panel
    /// draws it to be clicked (pg2 W2). `rounds`: [`EdgeCorner::Round`] turns it otherwise than
    /// [`EdgeCorner::Wrap`] (not over a fold of the parts, W128).
    Corner { at: [f64; 3], rounds: bool, corner: EdgeCorner },
    /// The corner at `at` is mitred though it is sharper than [`SHARPEST_MITRE`]: clicked so, or no wrapped
    /// cap builds there. Its point runs `slope` (the tangent of half the turn) past the corner for each
    /// millimetre the cap reaches to the outside.
    Sharp { at: [f64; 3], slope: f64 },
}

/// What is told of the corner at `at`, built as `corner`, where the path turns by `turn` radians.
fn corner_told(at: [f64; 3], turn: f64, corner: EdgeCorner, rounds: bool) -> Vec<EdgeNotice> {
    let mut told = vec![EdgeNotice::Corner { at, rounds, corner }];
    if corner == EdgeCorner::Material && sharp_turn(turn) {
        told.push(EdgeNotice::Sharp { at, slope: (turn.abs() / 2.0).det_tan() });
    }
    told
}

/// An edge weld's body, and what the user should know about it.
#[derive(Debug, Clone)]
pub struct Edge {
    pub body: Body,
    pub notices: Vec<EdgeNotice>,
}

/// The body of `weld`, its ends square.
///
/// # Errors
/// As [`edge_weld_shaped`].
pub fn edge_weld(weld: &EdgeWeld) -> Result<Edge> {
    edge_weld_shaped(weld, [EdgeEnd::Square; 2])
}

/// The body of `weld` with its path's start and end shaped as `ends` say. Each shape is cut from
/// the piece of the path at its end before the pieces are joined, so it never reaches another
/// piece: a taper is cut by a 45° ramp from the cap's full height down to the end, a rounded end
/// by a quarter round from there down to the end (both as long as the cap is high).
///
/// # Errors
/// [`EdgeRefusal::Invalid`] for a normal, offset or height that is not usable, sizes the model
/// cannot hold; [`EdgeRefusal::ConcaveTooDeep`] for a concave face
/// deeper than half the cap's width; [`EdgeRefusal::EndTooShort`] where the straight piece at a
/// shaped end is shorter than its shape (both shapes, on a one-piece path); [`EdgeRefusal::Path`]
/// for the path; [`EdgeRefusal::ArcTighterThanCap`] for an arc the cap would cross the centre of.
/// The errors of the kernel calls otherwise.
pub fn edge_weld_shaped(weld: &EdgeWeld, ends: [EdgeEnd; 2]) -> Result<Edge> {
    edge_weld_cornered(weld, ends, EdgeCorner::Wrap)
}

/// [`edge_weld_shaped`] with the path's corners turned as `asked` says, each corner as its own
/// point asks: wrapped round, rounded, or run on to a sharp mitre ([`EdgeCorner`]). Each corner is
/// told ([`EdgeNotice::Corner`]). Where the cap does not build with its sharpest corners wrapped unasked
/// ([`EdgeCorners::wrap_sharp`]), they are mitred ([`EdgeNotice::Sharp`]).
///
/// # Errors
/// Those of [`edge_weld_shaped`]; [`EdgeRefusal::Invalid`] for a sharp corner whose point passes
/// the model's size limit.
pub fn edge_weld_cornered(weld: &EdgeWeld, ends: [EdgeEnd; 2], asked: impl Into<EdgeCorners>) -> Result<Edge> {
    let asked = asked.into();
    match cornered(weld, ends, &asked) {
        Err(why) if asked.wrap_sharp => cornered(weld, ends, &EdgeCorners { wrap_sharp: false, ..asked }).map_err(|_| why),
        built => built,
    }
}

/// [`edge_weld_cornered`], refused where a corner does not build as asked.
fn cornered(weld: &EdgeWeld, ends: [EdgeEnd; 2], asked: &EdgeCorners) -> Result<Edge> {
    let n_pieces = weld.path.len();
    if !(weld.across.len() == 1 || weld.across.len() == n_pieces) {
        return bad("an edge weld needs one pair of toes, or one per piece of its path");
    }
    if !weld.across.iter().all(|&[lo, hi]| lo.is_finite() && hi.is_finite() && hi - lo > 0.0) {
        return bad("an edge weld whose toes are not finite or not apart");
    }
    let (height, shape) = cap_shape(weld.face)?;
    let narrowest = weld.across.iter().fold(f64::INFINITY, |m, &[lo, hi]| m.min(hi - lo));
    // deeper than half its width, the face's arc would be more than a half circle and cross the
    // cap's sides
    if let Shape::Concave { dip } = shape
        && dip > narrowest / 2.0
    {
        return Err(EdgeRefusal::ConcaveTooDeep { depth: dip, fits: narrowest / 2.0 });
    }
    if weld.normal == [0.0; 3] || !weld.normal.iter().all(|v| v.is_finite()) {
        return bad("an edge weld normal that is zero or not finite");
    }
    let tol = profiles::zone_tolerance()?;
    let [n, _] = affine::orthonormal_axes(weld.normal, [1.0, 0.0, 0.0])?;
    let laid = lay(weld.start, &weld.path, n, tol)?;
    let wide = weld.across.iter().fold(0.0_f64, |m, &[lo, hi]| m.max(lo.abs()).max(hi.abs()));
    let reach = laid.iter().map(Laid::reach).fold(0.0_f64, f64::max) + wide + height;
    if !reach.is_finite() || reach > profiles::MAX_COORD {
        return bad("an edge weld so large that it passes the model's size limit");
    }
    let quarter = affine::rotation([0.0; 3], n, FRAC_PI_2)?;
    let section = |i: usize| {
        let [lo, hi] = weld.across[if weld.across.len() == 1 { 0 } else { i }];
        Section { n, lo, hi, height, shape, tol }
    };
    let sites = end_sites(&laid, &weld.across, ends, height, &quarter, tol)?;

    let mut pieces = Vec::new();
    let last = laid.len().saturating_sub(1);
    for (i, piece) in laid.iter().enumerate() {
        let (a, b) = piece.ends();
        let (t0, _) = piece.tangents();
        // (a straight cap is swept from its end nearer the model's origin: swept to it, the far end's rounding
        // is more than the kernel allows a circle there, and a mitre with its corner at the origin was refused)
        let turned = matches!(piece, Laid::Line { .. }) && apart(b, [0.0; 3]) < apart(a, [0.0; 3]);
        let a = if turned { b } else { a };
        let sec = section(i);
        let Some(profile) = sec.part_at(a, affine::apply_point(&quarter, t0), Part::Whole)? else {
            return bad("an edge weld cap thinner than the zone tolerance");
        };
        let mut body = Some(match *piece {
            Laid::Line { t, length, .. } => profiles::extrude_curves(&profile, if turned { scale(t, -1.0) } else { t }, length, true)?,
            Laid::Arc { c, axis, radius, sweep, .. } => {
                // the centre lies to the left when turning left: the cap must not reach it
                let reaches = if axis == n { sec.hi } else { -sec.lo };
                if reaches >= radius - tol {
                    return Err(EdgeRefusal::ArcTighterThanCap { piece: i });
                }
                profiles::revolve_curves(&profile, c, axis, sweep, true, None)?
            }
        });
        // the path's start is shaped on its first piece, its end on its last, before any joining
        for (k, site) in sites.iter().enumerate() {
            if let Some(site) = site
                && ((k == 0 && i == 0) || (k == 1 && i == last))
            {
                body = site.shape(body, sec)?;
            }
        }
        pieces.push(body);
    }
    // at each corner the pieces' inner sides meet at its mitre (each runs past the corner's
    // section there, into the other); the section before it turned about the corner on its outer
    // side, or (sharp) the pieces' outer sides run on to the mitre. Rounded, the pieces end where
    // the bend round their inner toes' meeting point starts and stops, h tan(angle / 2) back from
    // the corner along each (h the inner toe's offset, left of the path turning left), so the bend
    // joins them face to face: started inside a piece, its faces would lie on the piece's and leave
    // them tangent, which the kernel cannot join (not a closed solid)
    let turns = corners(&laid, n, tol / narrowest)?;
    let mut bodies = Vec::new();
    let mut told = Vec::new();
    for notice in &turns {
        let SeamNotice::Corner { joint, angle } = *notice;
        let (_, b) = laid[joint - 1].ends();
        let (_, t1) = laid[joint - 1].tangents();
        let (t2, _) = laid[joint].tangents();
        let corner = asked.built(b, angle);
        told.extend(corner_told(b, angle, corner, true));
        let middle = affine::apply_point(&affine::rotation([0.0; 3], n, angle / 2.0)?, t1);
        let r = wide * (1.0 + (angle.abs() / 2.0).det_tan()) + height + 1.0;
        let sec = section(joint - 1);
        let h = if angle > 0.0 { sec.hi } else { sec.lo };
        let back = h * (angle / 2.0).det_tan();
        // shortcut: an arc piece is cut square to its end tangent, not at its own section there;
        // exact for lines, upgrade if rounded corners on arcs show a step
        let ends = if corner == EdgeCorner::Round {
            [(sub(b, scale(t1, back)), t1), (add(b, scale(t2, back)), scale(t2, -1.0))]
        } else {
            [(b, middle), (b, scale(middle, -1.0))]
        };
        for (k, (at, way)) in [joint - 1, joint].into_iter().zip(ends) {
            if let Some(body) = pieces[k].take() {
                let cut = past(at, way, affine::apply_point(&quarter, way), n, r)?;
                pieces[k] = solidcraft_kernel::boolean(&body, &cut, BoolOp::Cut)?;
            }
        }
        if corner == EdgeCorner::Material {
            bodies.extend(mitre([section(joint - 1), section(joint)], b, [t1, t2], angle, &quarter)?);
            continue;
        }
        // turning left (about n) the outer side is the right one, at negative offsets
        let (part, axis) = if angle > 0.0 { (Part::Right, n) } else { (Part::Left, scale(n, -1.0)) };
        let left = affine::apply_point(&quarter, t1);
        if corner == EdgeCorner::Round {
            // the whole section at the first piece's cut end turned about the inner toes' meeting
            // point on to the next piece's cut end
            let from = sub(b, scale(t1, back));
            if let Some(profile) = sec.part_at(from, left, Part::Whole)? {
                bodies.push(profiles::revolve_curves(&profile, add(from, scale(left, h)), axis, angle.abs(), true, None)?);
            }
            continue;
        }
        if let Some(profile) = section(joint - 1).part_at(b, left, part)? {
            bodies.push(profiles::revolve_curves(&profile, b, axis, angle.abs(), true, None)?);
        }
    }
    bodies.extend(pieces.into_iter().flatten());
    let body = match bodies.len() {
        0 => return bad("an edge weld cut away whole by its ends"),
        1 => bodies.remove(0),
        _ => {
            let all: Vec<&Body> = bodies.iter().collect();
            match solidcraft_kernel::union_all(&all) {
                Ok(body) => body,
                // the kernel's one-call union refuses some rounded corners (the convex cap at a 45°
                // turn, its point on the pieces' meeting edge) whose bodies it joins two at a time:
                // joined so, the straight pieces first
                Err(e) => one_by_one(&all.iter().rev().copied().collect::<Vec<_>>())?.ok_or(e)?,
            }
        }
    };
    // each corner's notice says how its own cap was built there (corners are asked one by one)
    let path = turns.into_iter().map(|t| {
        let SeamNotice::Corner { joint, angle } = t;
        EdgeNotice::Path(t, asked.built(laid[joint - 1].ends().1, angle))
    });
    Ok(Edge { body, notices: path.chain(told).collect() })
}

/// `bodies` joined one at a time, in order; none where a union leaves nothing.
fn one_by_one(bodies: &[&Body]) -> std::result::Result<Option<Body>, KernelError> {
    let Some((first, rest)) = bodies.split_first() else { return Ok(None) };
    let mut joined = (*first).clone();
    for body in rest {
        match solidcraft_kernel::boolean(&joined, body, BoolOp::Union)? {
            Some(both) => joined = both,
            None => return Ok(None),
        }
    }
    Ok(Some(joined))
}

/// Edge welds on `legs` that run on from one to the next over a fold of the parts (an edge's end
/// where the parts turn a corner, the cap on a face of each side): the first leg's start and the
/// last's end shaped as `ends` say, square where legs meet. Over an outside fold the cap flows
/// round, the section at the fold turned about the fold's edge on to the next leg, so it covers the
/// edge; in an inside fold each leg stops at the mitre. Each leg's own corners are turned as
/// `corners` says.
///
/// # Errors
/// Those of [`edge_weld_cornered`] for each leg; [`EdgeRefusal::Invalid`] for no legs, or legs that
/// do not meet end to start, fold about anything but their cap's width, or change width or face
/// at the fold.
pub fn edge_weld_folded(legs: &[EdgeWeld], ends: [EdgeEnd; 2], corners: impl Into<EdgeCorners>) -> Result<Edge> {
    let corners = corners.into();
    let Some(last) = legs.len().checked_sub(1) else {
        return bad("an edge weld with no legs");
    };
    let tol = profiles::zone_tolerance()?;
    let apart = |p: [f64; 3], q: [f64; 3]| sub(p, q).iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let mut pieces = Vec::new();
    let mut notices = Vec::new();
    for (i, leg) in legs.iter().enumerate() {
        let own = [if i == 0 { ends[0] } else { EdgeEnd::Square }, if i == last { ends[1] } else { EdgeEnd::Square }];
        let e = edge_weld_cornered(leg, own, corners.clone())?;
        notices.extend(e.notices);
        pieces.push(Some(e.body));
    }
    let mut bodies = Vec::new();
    for i in 1..legs.len() {
        let (a, b) = (&legs[i - 1], &legs[i]);
        if a.face != b.face {
            return bad("edge weld legs that change face at a fold");
        }
        let (height, shape) = cap_shape(a.face)?;
        let [na, _] = affine::orthonormal_axes(a.normal, [1.0, 0.0, 0.0])?;
        let [nb, _] = affine::orthonormal_axes(b.normal, [1.0, 0.0, 0.0])?;
        let (la, lb) = (lay(a.start, &a.path, na, tol)?, lay(b.start, &b.path, nb, tol)?);
        let (Some(pa), Some(pb), Some(&[lo, hi]), Some(&across_b)) = (la.last(), lb.first(), a.across.last(), b.across.first()) else {
            return bad("an edge weld leg with no path");
        };
        let ((_, at), (_, ta), (from, _), (tb, _)) = (pa.ends(), pa.tangents(), pb.ends(), pb.tangents());
        if apart(at, from) > tol {
            return bad("edge weld legs that do not meet end to start");
        }
        let left_a = affine::apply_point(&affine::rotation([0.0; 3], na, FRAC_PI_2)?, ta);
        let left_b = affine::apply_point(&affine::rotation([0.0; 3], nb, FRAC_PI_2)?, tb);
        let fold = affine::signed_unit_angle(left_a, na, nb)?;
        let turn = affine::rotation([0.0; 3], left_a, fold)?;
        if apart(affine::apply_point(&turn, ta), tb) > 1e-6 || apart(left_a, left_b) > 1e-6 {
            return bad("edge weld legs that do not fold about their cap's width");
        }
        if apart([lo, hi, 0.0], [across_b[0], across_b[1], 0.0]) > tol {
            return bad("edge weld legs that change width at a fold");
        }
        if fold.abs() < 1e-9 {
            continue;
        }
        let middle = affine::apply_point(&affine::rotation([0.0; 3], left_a, fold / 2.0)?, ta);
        let up = affine::apply_point(&affine::rotation([0.0; 3], left_a, FRAC_PI_2)?, middle);
        let slope = (fold.abs() / 2.0).det_tan();
        let r = lo.abs().max(hi.abs()) + height * (1.0 + slope) + 1.0;
        if fold < 0.0 {
            // in a fold each leg's cap stops at the mitre
            for (k, way) in [(i - 1, middle), (i, scale(middle, -1.0))] {
                if let Some(body) = pieces[k].take() {
                    pieces[k] = solidcraft_kernel::boolean(&body, &past(at, way, left_a, up, r)?, BoolOp::Cut)?;
                }
            }
        } else if let Some(profile) = (Section { n: na, lo, hi, height, shape, tol }).part_at(at, left_a, Part::Whole)? {
            // over an outside fold the section turned about the fold's edge (its foot) on to the
            // next leg: the cap covers the edge and flows round it
            bodies.push(profiles::revolve_curves(&profile, at, left_a, fold, true, None)?);
        }
    }
    bodies.extend(pieces.into_iter().flatten());
    let body = match bodies.len() {
        0 => return bad("an edge weld cut away whole by its ends"),
        1 => bodies.remove(0),
        _ => solidcraft_kernel::union_all(&bodies.iter().collect::<Vec<_>>())?,
    };
    Ok(Edge { body, notices })
}

/// The cap's section: its toes at offsets `lo` and `hi`, `height` at its highest.
#[derive(Clone, Copy)]
struct Section {
    n: [f64; 3],
    lo: f64,
    hi: f64,
    height: f64,
    shape: Shape,
    tol: f64,
}

/// The top of the cap's section.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// Flat: a mark.
    Mark,
    /// An arc rising `rise` from the toes to the full height in the middle.
    Convex { rise: f64 },
    /// An arc from the full height at the toes dipping `dip` in the middle.
    Concave { dip: f64 },
    /// From nothing at the toes up to the full height, level there ([`Section::blended`]).
    Blended,
}

/// The section's full height and its top for `face`.
fn cap_shape(face: EdgeFace) -> Result<(f64, Shape)> {
    match face {
        EdgeFace::Convex { height } if positive(height) => Ok((height, Shape::Convex { rise: height })),
        EdgeFace::Convex { .. } => bad("an edge weld cap height that is not finite and positive"),
        EdgeFace::Flush => Ok((FLUSH_MARK, Shape::Mark)),
        EdgeFace::Blended { height, .. } if positive(height) => Ok((height, Shape::Blended)),
        EdgeFace::Blended { .. } => bad("an edge weld cap height that is not finite and positive"),
        EdgeFace::Concave { depth } if positive(depth) => Ok((depth + FLUSH_MARK, Shape::Concave { dip: depth })),
        EdgeFace::Concave { .. } => bad("an edge weld concave depth that is not finite and positive"),
        EdgeFace::Crowned { height, crown } if positive(height) && crown.is_finite() => {
            if positive(crown) {
                if crown > height + 1e-9 {
                    return Err(EdgeRefusal::CrownTooLarge { crown, fits: height });
                }
                // a bulge as high as the face rises from nothing at the toes
                Ok((height, Shape::Convex { rise: if height - crown < 1e-9 { height } else { crown } }))
            } else if positive(-crown) {
                let fits = (height - FLUSH_MARK).max(0.0);
                if -crown > fits + 1e-9 {
                    return Err(EdgeRefusal::CrownTooLarge { crown: -crown, fits });
                }
                Ok((height, Shape::Concave { dip: -crown }))
            } else if height < FLUSH_MARK - 1e-9 {
                bad("an edge weld face lower than the flush mark")
            } else {
                Ok((height, Shape::Mark))
            }
        }
        EdgeFace::Crowned { .. } => bad("an edge weld face height that is not finite and positive"),
    }
}

/// Which part of the section a profile takes: all of it, or its part on one side of the path.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Whole,
    /// At offsets from 0 up (the path's left).
    Left,
    /// At offsets up to 0 (the path's right).
    Right,
}

impl Section {
    /// The closed profile of `part` of the section at `at`, `s` the unit left of the path there;
    /// `None` where that side holds none of it.
    fn part_at(&self, at: [f64; 3], s: [f64; 3], part: Part) -> Result<Option<Vec<Curve>>> {
        let p = |o: f64, z: f64| add(add(at, scale(s, o)), scale(self.n, z));
        let (lo, hi) = match part {
            Part::Whole => (self.lo, self.hi),
            Part::Left => (self.lo.max(0.0), self.hi),
            Part::Right => (self.lo, self.hi.min(0.0)),
        };
        if hi - lo <= self.tol {
            return Ok(None);
        }
        let (toe, middle) = match self.shape {
            Shape::Mark => {
                return Ok(Some(vec![
                    line(p(lo, 0.0), p(hi, 0.0)),
                    line(p(hi, 0.0), p(hi, self.height)),
                    line(p(hi, self.height), p(lo, self.height)),
                    line(p(lo, self.height), p(lo, 0.0)),
                ]));
            }
            Shape::Convex { rise } => (self.height - rise, self.height),
            Shape::Concave { dip } => (self.height, self.height - dip),
            Shape::Blended => return self.blended(at, s, [lo, hi]).map(Some),
        };
        let arc = curve::arc_through([p(self.lo, toe), p((self.lo + self.hi) / 2.0, middle), p(self.hi, toe)])?;
        let whole = match part {
            Part::Whole => true,
            Part::Left => self.lo >= 0.0,
            Part::Right => self.hi <= 0.0,
        };
        // the arc, then back to its start along the sides (none at a convex cap's toes) and the base
        let (span, back) = if whole {
            ([0.0, 1.0], vec![p(self.hi, toe), p(self.hi, 0.0), p(self.lo, 0.0), p(self.lo, toe)])
        } else {
            // the arc cut where the path's line, standing up along n, meets it
            let Some(cut) = curve::closest_to_ray(&arc, p(0.0, 0.0), self.n, self.tol)?.filter(|c| c.distance <= self.tol) else {
                return bad("an edge weld cap not met over its path");
            };
            if part == Part::Right {
                ([0.0, cut.parameter], vec![cut.point, p(0.0, 0.0), p(lo, 0.0), p(lo, toe)])
            } else {
                ([cut.parameter, 1.0], vec![p(hi, toe), p(hi, 0.0), p(0.0, 0.0), cut.point])
            }
        };
        let mut curves = profiles::curve_pieces(&arc, span)?;
        // a convex cap's toes stand on the base: no side there (of the three pieces back, the first
        // is the high toe's side and the last the low toe's, where the cut left them)
        let sides = toe > 0.0;
        for (i, pair) in back.windows(2).enumerate() {
            let side = match (whole, part) {
                (true, _) => i != 1,
                (false, Part::Left) => i == 0,
                (false, _) => i == 2,
            };
            if sides || !side {
                curves.push(line(pair[0], pair[1]));
            }
        }
        Ok(Some(curves))
    }
}

impl Section {
    /// [`Section::part_at`]'s profile between offsets `from` and `to` of a cap with blended toes: each half
    /// two arcs of one radius, out of the plates at a mitre's lift, level at the crest.
    fn blended(&self, at: [f64; 3], s: [f64; 3], [from, to]: [f64; 2]) -> Result<Vec<Curve>> {
        let p = |o: f64, z: f64| add(add(at, scale(s, o)), scale(self.n, z));
        let run = (self.hi - self.lo) / 2.0;
        let slope = self.height / run;
        let lift = crate::weld_mitre::RUN_OUT_LIFT.min(slope.det_atan2(1.0));
        // the angle `turn` where the arcs meet: 2 sin(turn) - sin(lift) to 1 + cos(lift) - 2 cos(turn) is run to height
        let c = ((1.0 + lift.det_cos() + slope * lift.det_sin()) / (2.0 * (1.0 + slope * slope).sqrt())).min(1.0);
        let turn = slope.det_atan2(1.0) + (1.0 - c * c).sqrt().det_atan2(c);
        let radius = run / (2.0 * turn.det_sin() - lift.det_sin());
        // how far in from the toe, and how high, where the rise has leaned over to `angle`
        let low = |angle: f64| [radius * (angle.det_sin() - lift.det_sin()), radius * (lift.det_cos() - angle.det_cos())];
        let high = |angle: f64| [run - radius * angle.det_sin(), self.height - radius * (1.0 - angle.det_cos())];
        let half = [[0.0, 0.0], low((lift + turn) / 2.0), low(turn), high(turn / 2.0), [run, self.height]];
        let left = half.map(|[x, z]| [self.lo + x, z]);
        let right = half.map(|[x, z]| [self.hi - x, z]);
        let arcs = [[left[0], left[1], left[2]], [left[2], left[3], left[4]], [right[4], right[3], right[2]], [right[2], right[1], right[0]]];
        let mut curves = Vec::new();
        // where the arcs start and end, between the sides cut
        let (mut start, mut end) = (None, None);
        for arc in arcs {
            let [a, _, b] = arc.map(|[o, _]| o);
            if b <= from + self.tol || a >= to - self.tol {
                continue;
            }
            let curve = curve::arc_through(arc.map(|[o, z]| p(o, z)))?;
            let cut = |o: f64| -> Result<(f64, [f64; 3])> {
                match curve::closest_to_ray(&curve, p(o, 0.0), self.n, self.tol)?.filter(|c| c.distance <= self.tol) {
                    Some(c) => Ok((c.parameter, c.point)),
                    None => bad("an edge weld cap not met over its path"),
                }
            };
            let (t0, first) = if a < from - self.tol { cut(from)? } else { (0.0, p(arc[0][0], arc[0][1])) };
            let (t1, last) = if b > to + self.tol { cut(to)? } else { (1.0, p(arc[2][0], arc[2][1])) };
            curves.extend(profiles::curve_pieces(&curve, [t0, t1])?);
            start = start.or(Some(first));
            end = Some(last);
        }
        let (Some(start), Some(end)) = (start, end) else { return bad("an edge weld cap with nothing over its path") };
        // back along the sides (none at the toes) and the base
        let back = [end, p(to, 0.0), p(from, 0.0), start];
        curves.extend(back.windows(2).filter(|w| apart(w[0], w[1]) > self.tol).map(|w| line(w[0], w[1])));
        Ok(curves)
    }
}

/// One shaped end of an edge weld: its shape, how far back from the end it reaches, the end, the
/// unit way out of the weld there, the unit left of that way about n, and the toes as offsets to
/// that left.
struct EndSite {
    end: EdgeEnd,
    need: f64,
    at: [f64; 3],
    out: [f64; 3],
    s: [f64; 3],
    toes: [f64; 2],
}

/// The shaped ends of a path `laid` with toes `across` (one pair, or one per piece), the start's
/// then the end's; `None` for a square end. Each shape needs a piece at its end at least as long as
/// it reaches back (the cap's `height`), both on a one-piece path.
fn end_sites(
    laid: &[Laid],
    across: &[[f64; 2]],
    ends: [EdgeEnd; 2],
    height: f64,
    quarter: &affine::Matrix,
    tol: f64,
) -> Result<[Option<EndSite>; 2]> {
    if ends == [EdgeEnd::Square; 2] {
        return Ok([None, None]);
    }
    let (Some(first), Some(last)) = (laid.first(), laid.last()) else {
        return bad("an edge weld with no path");
    };
    let toes = |i: usize| {
        across
            .get(if across.len() == 1 { 0 } else { i })
            .copied()
            .ok_or(EdgeRefusal::Invalid("an edge weld needs one pair of toes, or one per piece of its path"))
    };
    let [lo0, hi0] = toes(0)?;
    let [lo1, hi1] = toes(laid.len() - 1)?;
    let long = |end: EdgeEnd| if end == EdgeEnd::Square { 0.0 } else { height };
    let needs = [long(ends[0]), long(ends[1])];
    // whether an arc's centre lies to its left
    let left = |a: [f64; 3], t: [f64; 3], c: [f64; 3]| affine::distance_along(a, affine::apply_point(quarter, t), c) > 0.0;
    // how far straight back from its end `share` of a piece goes: an arc as far as its inner toe does,
    // for no more than a quarter turn (past that it comes back)
    let room = |piece: &Laid, [lo, hi]: [f64; 2], share: f64| match *piece {
        Laid::Line { length, .. } => length * share,
        Laid::Arc { a, c, t, radius, sweep, .. } => {
            let inner = radius - if left(a, t[0], c) { hi } else { -lo };
            inner.max(0.0) * (sweep * share).min(FRAC_PI_2).det_sin()
        }
    };
    let (has0, has1) = (room(first, [lo0, hi0], 1.0), room(last, [lo1, hi1], 1.0));
    for (need, has) in [(needs[0], has0), (needs[1], has1)] {
        if need > has + tol {
            return Err(EdgeRefusal::EndTooShort { needs: need, has });
        }
    }
    let both = 2.0 * room(first, [lo0, hi0], 0.5);
    if laid.len() == 1 && needs[0] > 0.0 && needs[1] > 0.0 && needs[0] + needs[1] > both + tol {
        return Err(EdgeRefusal::EndTooShort { needs: needs[0] + needs[1], has: both });
    }
    // what is cut at an arc's end stops at its centre: beyond it lies the rest of a turn past a quarter
    let clear = height + 1.0;
    let within = |piece: &Laid, [lo, hi]: [f64; 2]| match *piece {
        Laid::Arc { a, c, t, radius, .. } if left(a, t[0], c) => [lo, hi.min(radius - clear)],
        Laid::Arc { radius, .. } => [lo.max(clear - radius), hi],
        Laid::Line { .. } => [lo, hi],
    };
    let ([lo0, hi0], [lo1, hi1]) = (within(first, [lo0, hi0]), within(last, [lo1, hi1]));
    // at the start the way out runs back, so its left is the path's right
    let (a, _) = first.ends();
    let (t0, _) = first.tangents();
    let (_, b) = last.ends();
    let (_, t1) = last.tangents();
    let site = |end: EdgeEnd, need: f64, at: [f64; 3], out: [f64; 3], toes: [f64; 2]| {
        (end != EdgeEnd::Square).then(|| EndSite { end, need, at, out, s: affine::apply_point(quarter, out), toes })
    };
    Ok([site(ends[0], needs[0], a, scale(t0, -1.0), [-hi0, -lo0]), site(ends[1], needs[1], b, t1, [lo1, hi1])])
}

impl EndSite {
    /// `body`, the piece of the cap at this end (`None`: already cut away), with this end's shape
    /// cut from it; `sec` is the piece's section (its `n` and height are taken). `None` where the
    /// shape takes all of it.
    fn shape(&self, body: Option<Body>, sec: Section) -> Result<Option<Body>> {
        let Section { n, height, .. } = sec;
        let tool = end_tool(self.end, [self.need, height], [self.at, self.out, self.s, n], self.toes, height + 1.0)?;
        Ok(match body {
            Some(b) => solidcraft_kernel::boolean(&b, &tool, BoolOp::Cut)?,
            None => None,
        })
    }
}

/// What a tapered or rounded `end` cuts from a bead `height` high: all above its fall, over the
/// length `need`, to the base at the bead's end `at`; `out` the unit way out of the bead there, `n`
/// up from the base and `s` across, between the toes `lo` and `hi`, with `margin` more all round.
pub(crate) fn end_tool(end: EdgeEnd, [need, height]: [f64; 2], [at, out, s, n]: [[f64; 3]; 4], [lo, hi]: [f64; 2], margin: f64) -> Result<Body> {
    // in the plane of `out` and n at offset o: u along `out` from the end, z along n
    let q = |o: f64, u: f64, z: f64| add(add(add(at, scale(s, o)), scale(out, u)), scale(n, z));
    let (from, wide) = (lo - margin, hi - lo + 2.0 * margin);
    // above the fall from the full height `need` back to the base at the end: a ramp, or a
    // quarter round about the base `need` back
    let fall = if end == EdgeEnd::Taper {
        vec![line(q(from, -need, height), q(from, 0.0, 0.0))]
    } else {
        let mid = q(from, need * (FRAC_1_SQRT_2 - 1.0), height * FRAC_1_SQRT_2);
        profiles::curve_pieces(&curve::arc_through([q(from, -need, height), mid, q(from, 0.0, 0.0)])?, [0.0, 1.0])?
    };
    let back = [q(from, 0.0, 0.0), q(from, margin, 0.0), q(from, margin, height + margin), q(from, -need, height + margin), q(from, -need, height)];
    let profile: Vec<Curve> = fall.into_iter().chain(back.windows(2).map(|w| line(w[0], w[1]))).collect();
    Ok(profiles::extrude_curves(&profile, s, wide, true)?)
}

/// The sharp outer side of the corner `b` where the path turns `angle` (about n, left positive)
/// from the way `ways[0]` to `ways[1]`: the outer side of each piece's section (`secs`, the piece
/// before then after) run on past the corner, the first along its way in and the second back along
/// its way out, each as far as its outer toe needs and cut at the corner's mitre, the plane
/// through `b` square to the turn's middle way. Nothing where neither section reaches the outer
/// side.
fn mitre(secs: [Section; 2], b: [f64; 3], ways: [[f64; 3]; 2], angle: f64, quarter: &affine::Matrix) -> Result<Vec<Body>> {
    let n = secs[0].n;
    let (part, outer): (Part, fn(&Section) -> f64) = if angle > 0.0 { (Part::Right, |s| -s.lo) } else { (Part::Left, |s| s.hi) };
    let middle = affine::apply_point(&affine::rotation([0.0; 3], n, angle / 2.0)?, ways[0]);
    let across = affine::apply_point(quarter, middle);
    let slope = (angle.abs() / 2.0).det_tan();
    let mut bodies = Vec::new();
    for (k, sec) in secs.iter().enumerate() {
        let reach = outer(sec);
        let Some(profile) = sec.part_at(b, affine::apply_point(quarter, ways[k]), part)? else {
            continue;
        };
        // the outer toe meets the mitre `reach × tan(half the turn)` past the corner
        let margin = sec.height + 1.0;
        let run = reach * slope + margin;
        let r = run + reach + margin;
        if !(run.is_finite() && r <= profiles::MAX_COORD) {
            return bad("an edge weld corner so sharp that its point passes the model's size limit");
        }
        let (way, beyond) = if k == 0 { (ways[0], middle) } else { (scale(ways[1], -1.0), scale(middle, -1.0)) };
        let run_on = profiles::extrude_curves(&profile, way, run, true)?;
        bodies.extend(solidcraft_kernel::boolean(&run_on, &past(b, beyond, across, n, r)?, BoolOp::Cut)?);
    }
    Ok(bodies)
}

/// Everything within `r` of `b` past the plane through it along unit `u` and `v` on `way`'s side:
/// a block `r` deep, `2r` square, to cut what runs past a mitre.
pub(crate) fn past(b: [f64; 3], way: [f64; 3], u: [f64; 3], v: [f64; 3], r: f64) -> Result<Body> {
    if !(r.is_finite() && r <= profiles::MAX_COORD) {
        return bad("an edge weld corner so sharp that its point passes the model's size limit");
    }
    let p = |x: f64, y: f64| add(add(b, scale(u, x)), scale(v, y));
    Ok(profiles::extrude_curves(&closed(&[p(-r, -r), p(r, -r), p(r, r), p(-r, r)]), way, r, true)?)
}

/// The closed polygon through `corners`.
fn closed(corners: &[[f64; 3]]) -> Vec<Curve> {
    corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| line(a, b)).collect()
}

/// One plate of an edge weld and the record face that is its end.
#[derive(Debug, Clone, Copy)]
pub struct EdgePlate<'a> {
    pub body: &'a Body,
    pub end: usize,
}

/// The edge weld along `path` from `start` on the end of `plates[0]`, over every plate listed (the
/// plates the user picked, by an edge or a face of each, Q171), with `face`; `None` opens a convex
/// cap at [`proposed_height`] of the stack's width at the start. The tolerances are the edge rows of
/// [`crate::weld_tolerance`] in `settings`' standard at `level`, with the user's own values (Q135,
/// Q190). The plates are read, never changed.
///
/// The stack is read across the path at the start of every piece (each piece takes its own width)
/// and at the path's end; at each of those every gap between plates is checked and each plate's end
/// is read at both sides of its width, so an end that is tilted, stands proud or falls along the
/// path is met where it is. The cap stands on the lowest end met anywhere along the path.
///
/// # Errors
/// [`EdgeRefusal::OnePlate`], [`EdgeRefusal::EndNotFlat`], [`EdgeRefusal::EndNotSquare`] (an end
/// facing away from the first), [`EdgeRefusal::NotAlongside`], [`EdgeRefusal::EndsApart`] and
/// [`EdgeRefusal::GapTooWide`] where the plates do not take the weld; those of [`edge_weld`] for the
/// weld itself.
pub fn edge_weld_on(
    plates: &[EdgePlate],
    start: [f64; 3],
    path: &[SeamPiece],
    face: Option<EdgeFace>,
    settings: &WeldSettings,
    level: Level,
) -> Result<Edge> {
    edge_weld_on_shaped(plates, start, path, face, [EdgeEnd::Square; 2], settings, level)
}

/// [`edge_weld_on`] with the path's start and end shaped as `ends` say ([`edge_weld_shaped`]), before
/// the cap is cut where it runs into a plate.
///
/// # Errors
/// Those of [`edge_weld_on`] and [`edge_weld_shaped`].
pub fn edge_weld_on_shaped(
    plates: &[EdgePlate],
    start: [f64; 3],
    path: &[SeamPiece],
    face: Option<EdgeFace>,
    ends: [EdgeEnd; 2],
    settings: &WeldSettings,
    level: Level,
) -> Result<Edge> {
    edge_weld_on_as(plates, start, path, &EdgeAsked { face, ends, ..EdgeAsked::default() }, settings, level)
}

/// [`edge_weld_on_shaped`] with the face, the ends and the cap's width as `asked` says (its side is
/// not read: the path says where the weld goes). A width narrower than the stack is centred on the
/// joint (the middle of the gap between the plates beside the path), moved in where it would pass
/// the stack's side; a width past the stack spans the stack, with [`EdgeNotice::Wider`]. A new
/// convex cap opens at [`proposed_height`] of the width.
///
/// # Errors
/// Those of [`edge_weld_on_shaped`]; [`EdgeRefusal::NarrowerThanGap`] for a width that does not
/// reach across the gap at the joint; [`EdgeRefusal::JointMoves`] where a narrowed cap would leave
/// a joint that moves across the plates along a piece of the path; [`EdgeRefusal::Invalid`] for a
/// width that is not a size. With [`EdgeAsked::melt`] and no width set, each plate is melted at
/// most [`EDGE_MELT`] in from the joint; where that cap cannot follow the joint (those two
/// refusals) it spans the stack.
pub fn edge_weld_on_as(
    plates: &[EdgePlate],
    start: [f64; 3],
    path: &[SeamPiece],
    asked: &EdgeAsked,
    settings: &WeldSettings,
    level: Level,
) -> Result<Edge> {
    let melt = asked.melt && asked.width.is_none() && !settings.size.get("w").is_some_and(|w| *w > 0.0);
    match edge_weld_laid(plates, start, path, asked, settings, level, melt) {
        Err(EdgeRefusal::NarrowerThanGap { .. } | EdgeRefusal::JointMoves { .. }) if melt => {
            edge_weld_laid(plates, start, path, asked, settings, level, false)
        }
        built => built,
    }
}

/// [`edge_weld_on_as`], each plate melted at most [`EDGE_MELT`] in from the joint when `melt`.
fn edge_weld_laid(
    plates: &[EdgePlate],
    start: [f64; 3],
    path: &[SeamPiece],
    asked: &EdgeAsked,
    settings: &WeldSettings,
    level: Level,
    melt: bool,
) -> Result<Edge> {
    let EdgeAsked { face, ends, width, .. } = *asked;
    // the width typed in the weld's sizes (w) when none is asked here
    let width = width.or_else(|| settings.size.get("w").copied().filter(|w| *w > 0.0));
    if width.is_some_and(|w| !(w.is_finite() && w > 0.0)) {
        return bad("an edge weld width that is not a size");
    }
    if plates.len() < 2 {
        return Err(EdgeRefusal::OnePlate);
    }
    let tol = profiles::zone_tolerance()?;
    let Some(n) = plates[0].body.face_plane_normal(plates[0].end)? else {
        return Err(EdgeRefusal::EndNotFlat { plate: 0 });
    };
    let n = n.value;
    // each end's tilt against the first one's
    let mut tilt = 0.0_f64;
    for (i, p) in plates.iter().enumerate() {
        let Some(ni) = p.body.face_plane_normal(p.end)? else {
            return Err(EdgeRefusal::EndNotFlat { plate: i });
        };
        let cos = affine::distance_along([0.0; 3], n, ni.value);
        if cos <= 0.0 {
            return Err(EdgeRefusal::EndNotSquare { plate: i });
        }
        tilt = tilt.max(cos.min(1.0).det_acos().to_degrees());
    }
    let laid = lay(start, path, n, tol)?;
    let quarter = affine::rotation([0.0; 3], n, FRAC_PI_2)?;
    let mut far = 1.0;
    for p in plates {
        let b = p.body.exact_bounds()?;
        far += cad_geom::space_points::sides(b.min, b.max);
    }
    let left = |t: [f64; 3]| affine::apply_point(&quarter, t);

    // the stack at a station: where each plate lies across, and where its end lies along n.
    // A first look just below the start finds the plates and the highest end; the stack is then
    // read below that by the cap's height (a plate whose end dips lower is refused as a step), and
    // each end is read at both sides of its plate's width.
    let levels = |at: [f64; 3], s: [f64; 3], spans: &[(f64, f64)]| -> Result<(f64, f64)> {
        let (mut top, mut low) = (f64::NEG_INFINITY, f64::INFINITY);
        for (i, (p, &(lo, hi))) in plates.iter().zip(spans).enumerate() {
            // (a plate the cap does not reach)
            if hi - lo <= tol {
                continue;
            }
            let inset = ((hi - lo) / 100.0).min(0.01);
            for o in [lo + inset, hi - inset] {
                let Some(up) = end_height(p, add(at, scale(s, o)), n, far)? else {
                    return Err(EdgeRefusal::NotAlongside { plate: i });
                };
                top = top.max(up);
                low = low.min(up);
            }
        }
        Ok((top, low))
    };
    let across_of = |sp: &[(f64, f64)]| [sp.iter().fold(f64::INFINITY, |m, s| m.min(s.0)), sp.iter().fold(f64::NEG_INFINITY, |m, s| m.max(s.1))];
    // where a cap `w` wide lies across a stack, and the gap it bridges: centred on the joint (the
    // middle of the gap or overlap between the plates either side of the path, the one nearest it),
    // moved in where it would pass the stack's side; a stack no wider is spanned whole
    let cap_of = |spans: &[(f64, f64)], w: f64| -> ([f64; 2], f64) {
        let whole = across_of(spans);
        if w >= whole[1] - whole[0] - tol {
            return (whole, 0.0);
        }
        let mut sorted = spans.to_vec();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let joint = sorted
            .windows(2)
            .map(|p| ((p[0].1 + p[1].0) / 2.0, (p[1].0 - p[0].1).max(0.0)))
            .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
            .unwrap_or(((whole[0] + whole[1]) / 2.0, 0.0));
        let lo = (joint.0 - w / 2.0).max(whole[0]).min(whole[1] - w);
        ([lo, lo + w], joint.1)
    };
    let look = |at: [f64; 3], s: [f64; 3], depth: f64, w: Option<f64>| -> Result<Look> {
        let spans = stack_at(plates, at, s, n, far, tol, depth)?;
        // the ends under the cap only: farther off a plate may fall away over a bend or a chamfer
        // (B31-3: a step of 1.04 at two return flanges' level mitre)
        let [lo, hi] = w.map_or([f64::NEG_INFINITY, f64::INFINITY], |w| cap_of(&spans, w).0);
        let under: Vec<(f64, f64)> = spans.iter().map(|&(a, b)| (a.max(lo), b.min(hi))).collect();
        let (top, low) = levels(at, s, &under)?;
        Ok(Look { spans, top, low, tip: None })
    };
    // the stack at end `e` (0 its start, 1 its end) of piece `i`. Where every plate's end comes as
    // far as that but one has nothing below it there, the plates come to a point: they are as wide
    // as at the piece's other end, or half way along it where that is a point too
    let look_at = |i: usize, e: usize, depth: f64, w: Option<f64>| -> Result<Look> {
        let piece = &laid[i];
        let ((a, b), (t0, t1)) = (piece.ends(), piece.tangents());
        let (at, s, out, other_at, other_s) = if e == 0 { (a, left(t0), scale(t0, -1.0), b, left(t1)) } else { (b, left(t1), t1, a, left(t0)) };
        let own = look(at, s, depth, w);
        if !matches!(own, Err(EdgeRefusal::NotAlongside { .. })) {
            return own;
        }
        let comes_as_far = |p: &EdgePlate| {
            let foremost = end_near(p, add(at, scale(out, far)))?;
            if affine::distance_along([0.0; 3], out, sub(at, foremost)) <= MEET { end_near(p, at) } else { None }
        };
        let Some(tips) = plates.iter().map(comes_as_far).collect::<Option<Vec<_>>>() else {
            return own;
        };
        let mut other = look(other_at, other_s, depth, w);
        // shortcut: a bend whose two ends are both points stays refused, upgrade when one turns up
        if matches!(other, Err(EdgeRefusal::NotAlongside { .. })) && matches!(piece, Laid::Line { .. }) {
            other = look(scale(add(a, b), 0.5), s, depth, w);
        }
        let Ok(mut seen) = other else { return own };
        // the ends' heights and the gap are the point's own: they can differ from the other end's
        for &q in &tips {
            let up = affine::distance_along([0.0; 3], n, sub(q, at));
            seen.top = seen.top.max(up);
            seen.low = seen.low.min(up);
        }
        // shortcut: the gap at a point is read between two plates; of three or more only the gaps
        // read at the other place count, upgrade if such a stack opens towards its point
        let across = match (plates, &tips[..]) {
            ([first, _], &[_, q]) => end_near(first, q).map(|r| affine::distance_along([0.0; 3], s, sub(q, r)).abs()),
            _ => None,
        };
        seen.tip = Some(across.unwrap_or(0.0));
        Ok(seen)
    };
    let Look { spans: mut first_look, top: top0, .. } = look_at(0, 0, 10.0 * tol, None)?;
    // melted, a first piece that narrows towards its start (From just inside a mitre's outside
    // corner) takes the width its other end melts: the same weld whichever way the path runs
    let melted = |spans: &[(f64, f64)]| spans.iter().map(|&(lo, hi)| (hi - lo).min(EDGE_MELT)).sum::<f64>();
    if melt
        && melted(&first_look) < EDGE_MELT * first_look.len() as f64 - tol
        && let Ok(end) = look_at(0, 1, 10.0 * tol, None)
        && melted(&end.spans) > melted(&first_look) + tol
    {
        first_look = end.spans;
    }
    // (nor is a plate with its end's side rounded, a rolled angle's toe, only as wide as the flat left
    // on it: 1.5 of 5 mm, whose cap then stood on the rounding, told as a step of 0.76, B8-9)
    let high = proposed_height(melted(&first_look));
    if melt
        && let Ok(deeper) = look_at(0, 0, (high - top0).max(10.0 * tol), None)
        && melted(&deeper.spans) > melted(&first_look) + tol
    {
        first_look = deeper.spans;
    }
    let rough = across_of(&first_look);
    // melted: the stack less what each plate has past EDGE_MELT; a stack no wider is spanned whole
    let width = if melt {
        let past: f64 = first_look.iter().map(|&(lo, hi)| (hi - lo - EDGE_MELT).max(0.0)).sum();
        (past > tol).then_some(rough[1] - rough[0] - past)
    } else {
        width
    };
    let reads = match face {
        Some(EdgeFace::Convex { height } | EdgeFace::Blended { height, .. } | EdgeFace::Crowned { height, .. }) => height,
        Some(EdgeFace::Flush | EdgeFace::Concave { .. }) => 10.0 * tol,
        None => proposed_height(width.unwrap_or(f64::INFINITY).min(rough[1] - rough[0])),
    };
    // below the path's plane by this much, the stack is read at the highest end less the cap
    let depth = (reads - top0).max(10.0 * tol);

    // the stack at the path's start, at each further piece's start and at the path's end: where
    // each plate lies across (each piece takes its own width) and where its end lies along n
    let mut notices_early = Vec::new();
    let stations: Vec<(usize, usize)> = (0..laid.len()).flat_map(|i| [(i, 0), (i, 1)]).collect();
    let (mut top, mut low) = (f64::NEG_INFINITY, f64::INFINITY);
    let (mut gap, mut overlap) = (f64::NEG_INFINITY, 0.0_f64);
    let mut thinnest = f64::INFINITY;
    let mut reads_across = Vec::with_capacity(stations.len());
    // the cap asked narrower than the stack: where it lies at each station, and the gap it bridges
    let mut narrowed = Vec::with_capacity(stations.len());
    let mut wider = 0.0_f64;
    for &(i, e) in &stations {
        let Look { spans, top: t, low: l, tip } = look_at(i, e, depth, width)?;
        top = top.max(t);
        low = low.min(l);
        thinnest = spans.iter().fold(thinnest, |m, s| m.min(s.1 - s.0));
        if let Some(opens) = tip {
            gap = gap.max(opens);
            // (as wide as read elsewhere is no thickness: across a mitre it is the bars' width)
            thinnest = thinnest.min(EDGE_MELT);
        }
        let mut sorted = spans.clone();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        for pair in sorted.windows(2) {
            gap = gap.max(pair[1].0 - pair[0].1);
            overlap = overlap.max(pair[0].1 - pair[1].0);
        }
        let whole = across_of(&spans);
        reads_across.push(whole);
        if let Some(w) = width {
            let stack = whole[1] - whole[0];
            if w > stack + tol {
                wider = wider.max(stack);
            }
            narrowed.push(cap_of(&spans, w));
        }
    }
    if let Some(w) = width {
        if let Some(&(_, g)) = narrowed.iter().find(|&&(_, g)| g >= w - tol) {
            return Err(EdgeRefusal::NarrowerThanGap { width: w, gap: g });
        }
        // (a melted cap was not asked: no notice where the stack narrows under it)
        if wider > 0.0 && !melt {
            notices_early.push(EdgeNotice::Wider { asked: w, spans: wider });
        }
    }
    // the cap's toes at each station: the whole stack, or the width asked
    let mut caps: Vec<[f64; 2]> = if width.is_some() { narrowed.iter().map(|&(c, _)| c).collect() } else { reads_across.clone() };
    // over three or more plates the path is the cap's own middle, not one of their joints
    if let Some(w) = width.filter(|_| plates.len() > 2) {
        for (cap, whole) in caps.iter_mut().zip(&reads_across) {
            if w < whole[1] - whole[0] - tol {
                let lo = (-w / 2.0).max(whole[0]).min(whole[1] - w);
                *cap = [lo, lo + w];
            }
        }
    }
    // the stack can taper to nothing at one end of a piece (a mitre's corner): the width asked is
    // held where the stack is wider than it, at both ends of that piece
    if let Some(w) = width {
        let wide = |k: usize| reads_across.get(k).is_some_and(|r| r[1] - r[0] > w + tol);
        for (piece, ends) in caps.chunks_mut(2).enumerate() {
            if let [a, b] = ends {
                match (wide(2 * piece), wide(2 * piece + 1)) {
                    (true, false) => *b = *a,
                    (false, true) => *a = *b,
                    _ => {}
                }
            }
        }
    }
    let first = caps[0];
    let face = face.unwrap_or(EdgeFace::Convex { height: proposed_height(first[1] - first[0]) });
    let fills = fills(face, first[1] - first[0]);
    let sizes = Sizes { t: thinnest, reach: Some(fills), ..Sizes::default() };
    let band = |d: Deviation| settings.tolerance(Joint::Edge, d, sizes, level);
    let silent = |d: Deviation| band(d).map_or(tol, |b| b.silent.max(tol));

    let mut notices = notices_early;
    // (a value of the user's own silences no gap or step the cap does not fill, nor a joint that moves over half the cap's
    // width, out from under it: those are refused all the same, W645)
    let own_to = |d: Deviation, most: f64| if band(d).is_some_and(|b| b.user) { silent(d).min(most.max(tol)) } else { silent(d) };
    let filled = |d: Deviation| own_to(d, fills - tol);
    let drifts = own_to(Deviation::Drift, width.unwrap_or(first[1] - first[0]) / 2.0);
    if gap > filled(Deviation::Gap) {
        if gap >= fills {
            return Err(EdgeRefusal::GapTooWide { gap, fits: fills });
        }
        notices.push(EdgeNotice::Gap { by: gap });
    }
    if overlap > silent(Deviation::Overlap) {
        notices.push(EdgeNotice::Overlap { by: overlap });
    }
    if tilt > band(Deviation::Tilt).map_or(0.0, |b| b.silent) {
        notices.push(EdgeNotice::Tilt { degrees: tilt });
    }
    let step = top - low;
    let within = step <= filled(Deviation::Misalignment);
    if !within {
        if step >= fills {
            return Err(EdgeRefusal::EndsApart { step });
        }
        let outside = band(Deviation::Misalignment).filter(|b| b.outside.is_some_and(|o| step > o)).map(|b| b.source);
        notices.push(EdgeNotice::Step { by: step, outside });
    }
    let (base, lift) = stands(face, [top, low], within);

    // the stations run start, end of piece 0, start of piece 1, its end, …: piece i starts at 2 i
    let across: Vec<[f64; 2]> = (0..laid.len()).map(|i| caps[2 * i]).collect();
    // each piece's cap is the one at its start: a narrowed cap must lie the same at its end, or it
    // would leave the joint there
    if let Some(w) = width {
        for (piece, ends) in caps.chunks(2).enumerate() {
            if let [a, b] = ends {
                let by = (b[0] - a[0]).abs().max((b[1] - a[1]).abs());
                if by > drifts {
                    return Err(EdgeRefusal::JointMoves { width: w, by, piece });
                }
            }
        }
    }
    let mut drift = 0.0_f64;
    // (the cap's own width: a melted or typed one stays as wide where a mitre's stack tapers away)
    for pair in caps.windows(2) {
        drift = drift.max((pair[1][0] - pair[0][0]).abs()).max((pair[1][1] - pair[0][1]).abs());
    }
    if drift > drifts {
        notices.push(EdgeNotice::Drift { by: drift });
    }

    let face = if lift > 0.0 { lifted(face, lift)? } else { face };
    let foot = scale(n, base);
    let weld = EdgeWeld { start: add(start, foot), path: path.iter().map(|p| moved(p, foot)).collect(), normal: n, across, face };
    let mut edge = edge_weld_shaped(&weld, ends)?;
    // the cap stands on the lowest end: cut away where it runs into a plate's end above it
    if top - base > tol {
        for p in plates {
            edge.body = solidcraft_kernel::boolean(&edge.body, p.body, BoolOp::Cut)?.ok_or(EdgeRefusal::Invalid("an edge weld cut away whole"))?;
        }
    }
    // the weld metal thickness `s` (ISO 2553:2019 5.10, Table 6 No. 7), from the cap's face down to the bottom of the
    // penetration: a flat slab under the plane the cap stands on, as deep as `s` leaves under the cap's middle and as
    // wide as the cap, lying in the plates (penetration is part of the bead, 18 Dec).
    // shortcut: the slab is not turned round the path's corners (hidden in the plates); upgrade if
    // a cut section shows the notch
    if let Some(depth) = depth_in_plates(settings, cap_shape(face)?, &mut notices)? {
        let sunk = scale(n, base - depth);
        let slab = EdgeWeld {
            start: add(start, sunk),
            path: path.iter().map(|p| moved(p, sunk)).collect(),
            normal: n,
            across: weld.across.clone(),
            face: EdgeFace::Crowned { height: depth, crown: 0.0 },
        };
        let below = edge_weld_shaped(&slab, [EdgeEnd::Square; 2])?;
        edge.body = solidcraft_kernel::boolean(&edge.body, &below.body, BoolOp::Union)?
            .ok_or(EdgeRefusal::Invalid("an edge weld whose depth leaves nothing"))?;
    }
    edge.notices.extend(notices);
    Ok(edge)
}

/// How deep under the plane its cap stands on an edge weld lies in the plates: its weld metal thickness `s` less what the
/// cap's middle, `height` high with `shape`, has of it. None without `s`, and, told, where the cap has all of it or nearly so.
fn depth_in_plates(settings: &WeldSettings, (height, shape): (f64, Shape), notices: &mut Vec<EdgeNotice>) -> Result<Option<f64>> {
    let Some(&asked) = settings.size.get("s") else { return Ok(None) };
    if !positive(asked) {
        return bad("an edge weld depth `s` that is not a size");
    }
    let height = if let Shape::Concave { dip } = shape { height - dip } else { height };
    // (a slab takes no less than a flush mark, but for the rounding: 1.2 less 1)
    if asked - height < FLUSH_MARK - 1e-9 {
        notices.push(EdgeNotice::Shallow { asked, height });
        return Ok(None);
    }
    Ok(Some(asked - height))
}

/// How wide a gap and how high a step between the plates' ends a cap `width` wide with `face`
/// bridges: less than its height. A flat or concave face is a mark in its middle, with no height
/// of its own there: it bridges what the convex cap a new weld opens with would (Q169).
fn fills(face: EdgeFace, width: f64) -> f64 {
    let opens = proposed_height(width);
    match face {
        EdgeFace::Convex { height } | EdgeFace::Blended { height, .. } => height,
        EdgeFace::Flush | EdgeFace::Concave { .. } => opens,
        EdgeFace::Crowned { height, crown } if crown > 0.0 => height,
        EdgeFace::Crowned { height, crown } if crown < 0.0 => (height + crown - FLUSH_MARK).max(opens),
        EdgeFace::Crowned { height, .. } => height.max(opens),
    }
}

/// Where a cap with `face` stands on ends from `top` down to `low`, and how much higher it is made to
/// fill the step up to its own face: on the highest end where they are level ([`MEET`]); on the
/// lowest, filled up to the highest, where the step is `within` the tolerance (the weld counts as
/// perfect, so its face stays whole on the highest) or the face is a mark, which the step would
/// swallow; else on the lowest as it is.
fn stands(face: EdgeFace, [top, low]: [f64; 2], within: bool) -> (f64, f64) {
    let bulges = matches!(face, EdgeFace::Convex { .. } | EdgeFace::Blended { .. }) || matches!(face, EdgeFace::Crowned { crown, .. } if crown > 0.0);
    if within && top - low <= MEET {
        (top, 0.0)
    } else if within || !bulges {
        (low, top - low)
    } else {
        (low, 0.0)
    }
}

/// `face` standing `by` higher on straight sides.
fn lifted(face: EdgeFace, by: f64) -> Result<EdgeFace> {
    let (height, shape) = cap_shape(face)?;
    let crown = match shape {
        Shape::Mark => 0.0,
        Shape::Convex { rise } => rise,
        Shape::Concave { dip } => -dip,
        Shape::Blended => return Ok(EdgeFace::Blended { height: height + by, overlap: 0.0 }),
    };
    Ok(EdgeFace::Crowned { height: height + by, crown })
}

/// The edge weld along a flush joint [`find_joints`](crate::weld_joints::find_joints) found between
/// `parts` (given in the same order): the plates' ends are the joint's two flush faces, the path its
/// straight run, `ends` its start's and its last end's shapes; as [`edge_weld_on`] otherwise.
///
/// # Errors
/// [`EdgeRefusal::Invalid`] for an inside corner (a fillet's joint, not an edge weld's), a joint
/// round a bend, or a joint naming a part other than the two given; those of [`edge_weld_on`]
/// otherwise.
pub fn edge_weld_found(
    parts: [&Body; 2],
    joint: &FoundJoint,
    face: Option<EdgeFace>,
    ends: [End; 2],
    settings: &WeldSettings,
    level: Level,
) -> Result<Edge> {
    let shape = |e: End| match e {
        End::Taper => EdgeEnd::Taper,
        End::Round => EdgeEnd::Round,
        _ => EdgeEnd::Square,
    };
    let asked = EdgeAsked { face, ends: ends.map(shape), ..EdgeAsked::default() };
    edge_weld_found_as(parts, joint, &asked, settings, level)?.pop().ok_or(EdgeRefusal::Invalid("an edge weld on no side"))
}

/// The edge welds along a flush joint found between `parts`, as `asked`: on the joint's own faces
/// (the arrow side), on the plates' far ends behind them (the other side), or one on each (arrow
/// side first). The other side's ends are found by a ray from beyond each plate's end, at the
/// middle of the joint and of the plate's width there, back through the plate: the last face it
/// leaves by must be flat and face away from the joint's. Each weld is read and built as
/// [`edge_weld_on_shaped`] does, its path the joint's run laid onto the first plate's far end.
///
/// # Errors
/// [`EdgeRefusal::Invalid`] for an inside corner (a fillet's joint, not an edge weld's) or a joint
/// naming a part other than the two given; [`EdgeRefusal::NoOtherSide`] where a plate has no flat
/// far end; those of [`edge_weld_on_shaped`] otherwise.
pub fn edge_weld_found_as(parts: [&Body; 2], joint: &FoundJoint, asked: &EdgeAsked, settings: &WeldSettings, level: Level) -> Result<Vec<Edge>> {
    if joint.kind != JointKind::Flush {
        return Err(EdgeRefusal::Invalid("an edge weld needs a flush joint: the plates' ends side by side"));
    }
    let on = |joint: &FoundJoint| {
        // along round ends (a plate's rounded corner, a disc's rim) the way out turns with the arc
        if let Some(arc) = round::round_arc(joint.arc, joint.air) {
            return round::round_weld(parts, joint, arc, asked, settings, level);
        }
        // round a bend (ED22) the cap follows the joint's arc, about its axis as the end faces see it
        // (their normal is the joint's air)
        let [start, to] = joint.path;
        let piece = match joint.arc {
            None => SeamPiece::Line { to },
            Some(arc) => {
                let turn = if affine::distance_along([0.0; 3], joint.air, arc.axis) >= 0.0 { Turn::Left } else { Turn::Right };
                SeamPiece::Arc { center: arc.centre, to, turn }
            }
        };
        edge_weld_on_as(&plates_of(parts, joint)?, start, &[piece], asked, settings, level)
    };
    let mut welds = Vec::new();
    if asked.side != EdgeSide::Other {
        welds.push(on(joint)?);
    }
    if asked.side != EdgeSide::Arrow {
        welds.push(on(&far_joint(parts, joint)?)?);
    }
    Ok(welds)
}

/// The two plates of `joint` with their flush ends.
fn plates_of<'a>(parts: [&'a Body; 2], joint: &FoundJoint) -> Result<[EdgePlate<'a>; 2]> {
    let [a, b] = joint.faces;
    let (Some(&pa), Some(&pb)) = (parts.get(a.part), parts.get(b.part)) else {
        return bad("a found joint names a part other than the two given");
    };
    Ok([EdgePlate { body: pa, end: a.face }, EdgePlate { body: pb, end: b.face }])
}

/// Flush `joint` as it is on the other side: its run on the first plate's far end behind it, the open
/// side there, the plates' far ends its faces. (Its `edge` stays the one the joint was found by.)
///
/// # Errors
/// [`EdgeRefusal::NoOtherSide`] where a plate has no flat far end, and along round ends (a plate's
/// rounded corner, a disc's rim); [`EdgeRefusal::Invalid`] for a joint naming a part other than the two.
pub(crate) fn far_joint(parts: [&Body; 2], joint: &FoundJoint) -> Result<FoundJoint> {
    if round::round_arc(joint.arc, joint.air).is_some() {
        return Err(EdgeRefusal::NoOtherSide { plate: 0 });
    }
    let (behind, by) = far_ends(&plates_of(parts, joint)?, joint)?;
    let back = scale(joint.air, -by);
    let mut far = joint.clone();
    for (face, plate) in far.faces.iter_mut().zip(&behind) {
        face.face = plate.end;
    }
    far.path = joint.path.map(|p| add(p, back));
    far.arc = joint.arc.map(|arc| solidcraft_kernel::RunArc { centre: add(arc.centre, back), ..arc });
    far.air = scale(joint.air, -1.0);
    Ok(far)
}

/// Whether `joint`'s plates have far ends behind it, as [`edge_weld_found_as`] needs for its
/// other side, without building anything (the Weld panel greys Other side where they have none).
///
/// # Errors
/// [`EdgeRefusal::NoOtherSide`] where a plate has no flat far end; [`EdgeRefusal::EndsApart`] where the
/// far ends lie further apart than any cap of the sizes in `settings` fills (a sheet's end on an
/// upright's face); [`EdgeRefusal::Invalid`] for a joint naming a part other than the two given.
pub fn edge_far_ends(parts: [&Body; 2], joint: &FoundJoint, settings: &WeldSettings) -> Result<()> {
    let behind = plates_of(parts, &far_joint(parts, joint)?)?;
    let [from, _] = joint.path;
    let (Some(p), Some(q)) = (end_near(&behind[0], from), end_near(&behind[1], from)) else { return Ok(()) };
    let step = affine::distance_along(p, joint.air, q).abs();
    let size = |key: &str| settings.size.get(key).copied().unwrap_or(0.0);
    let width = size("w").max(2.0 * EDGE_MELT + joint.gap[0].max(joint.gap[1]));
    if step >= size("h").max(size("c")).max(proposed_height(width)) { Err(EdgeRefusal::EndsApart { step }) } else { Ok(()) }
}

/// Each of `plates`' far end behind `joint` (its ends' faces, `air` out of them), and how far
/// behind the joint's run the first plate's lies along `air`: a ray from beyond the plate's end, at
/// the middle of the run and of the plate's width there, back along `air` through the plate; the
/// last face it leaves by, which must be flat and face away from `air`.
fn far_ends<'a>(plates: &[EdgePlate<'a>; 2], joint: &FoundJoint) -> Result<([EdgePlate<'a>; 2], f64)> {
    let tol = profiles::zone_tolerance()?;
    let n = joint.air;
    let [start, end] = joint.path;
    // half way along the run, and square to it there: on a bend's arc, not on its chord
    let (middle, along) = match joint.arc {
        None => (add(scale(start, 0.5), scale(end, 0.5)), sub(end, start)),
        Some(arc) => {
            let middle = affine::apply_point(&affine::rotation(arc.centre, arc.axis, arc.sweep / 2.0)?, start);
            (middle, affine::apply_point(&affine::rotation([0.0; 3], arc.axis, FRAC_PI_2)?, sub(middle, arc.centre)))
        }
    };
    let Some(t) = affine::directed_unit(along) else {
        return bad("a found joint whose run has no length");
    };
    let s = affine::apply_point(&affine::rotation([0.0; 3], n, FRAC_PI_2)?, t);
    let mut far = 1.0;
    for p in plates {
        let b = p.body.exact_bounds()?;
        far += cad_geom::space_points::sides(b.min, b.max);
    }
    let spans = stack_at(plates, middle, s, n, far, tol, 10.0 * tol)?;
    let mut behind = *plates;
    let mut depth = 0.0;
    for (i, (p, &(lo, hi))) in plates.iter().zip(&spans).enumerate() {
        let from = add(add(middle, scale(s, (lo + hi) / 2.0)), scale(n, far));
        let hits = p.body.face_hits_by_ray(from, scale(n, -1.0))?;
        let Some(out) = hits.last().filter(|h| h.distance > far + tol) else {
            return Err(EdgeRefusal::NoOtherSide { plate: i });
        };
        let faces_away = p.body.face_plane_normal(out.face)?.is_some_and(|m| affine::distance_along([0.0; 3], n, m.value) < 0.0);
        if !faces_away {
            return Err(EdgeRefusal::NoOtherSide { plate: i });
        }
        behind[i].end = out.face;
        if i == 0 {
            depth = out.distance - far;
        }
    }
    Ok((behind, depth))
}

/// The stack at one station of an edge weld's path.
struct Look {
    /// Where each plate lies across the path.
    spans: Vec<(f64, f64)>,
    /// How high the plates' ends stand there, the highest and the lowest.
    top: f64,
    low: f64,
    /// Where the plates come to a point at the station, `spans` read elsewhere on the piece: the
    /// gap between two of them at the point itself.
    tip: Option<f64>,
}

/// The point of `p`'s end face nearest `at`.
fn end_near(p: &EdgePlate, at: [f64; 3]) -> Option<[f64; 3]> {
    p.body.closest_to_point(&[p.end], &[], at).ok().flatten().map(|c| c.to)
}

/// How high `p` stands at `c`, along unit `n` from it: its end face, where that lies over or under
/// `c`, else the face a ray down from `far` above meets first.
fn end_height(p: &EdgePlate, c: [f64; 3], n: [f64; 3], far: f64) -> Result<Option<f64>> {
    let hits = p.body.face_hits_by_ray(add(c, scale(n, far)), scale(n, -1.0))?;
    if let Some(hit) = hits.iter().find(|h| h.face == p.end) {
        return Ok(Some(far - hit.distance));
    }
    // where the end runs into another leg of the plate (a notch's corner), the ray slides down
    // that leg's side: it meets the leg's top, not the end it stops at
    if let Some(q) = end_near(p, c) {
        let up = affine::distance_along([0.0; 3], n, sub(q, c));
        if apart(q, add(c, scale(n, up))) <= MEET {
            return Ok(Some(up));
        }
    }
    Ok(hits.first().map(|h| far - h.distance))
}

/// Where each of `plates` lies across the path at `at` (offsets along `s`, the path's left there):
/// one ray across, `depth` below the path's plane, from beyond every plate; deeper where a plate's
/// end lies lower than the ray, down to `far`.
fn stack_at(plates: &[EdgePlate], at: [f64; 3], s: [f64; 3], n: [f64; 3], far: f64, tol: f64, depth: f64) -> Result<Vec<(f64, f64)>> {
    let mut depth = depth;
    // (deep down the ray passes under every plate: the one refused is the one met at no depth)
    let mut met = vec![false; plates.len()];
    loop {
        let q = add(at, scale(n, -depth));
        let from = add(q, scale(s, -far));
        let mut spans = Vec::new();
        let mut missing = None;
        for (i, p) in plates.iter().enumerate() {
            let mut hits: Vec<f64> = p.body.face_hits_by_ray(from, s)?.iter().map(|h| h.distance - far).collect();
            hits.sort_by(f64::total_cmp);
            // (a ray along the seam of two faces, where a bend meets its leg or at a hem's fold,
            // hits the sheet's face twice at one place: one crossing, the ray inside on one side of
            // it only. A ray grazing an edge, in and out at one place, keeps both hits: dropping one
            // pairs the rest wrongly, SM13's return flanges read 38 mm apart)
            let step = (10.0 * tol).max(1e-3);
            let inside = |d: f64| p.body.contains(add(from, scale(s, d + far)).into());
            let mut offsets: Vec<f64> = Vec::with_capacity(hits.len());
            let mut k = 0;
            while k < hits.len() {
                let mut j = k + 1;
                while j < hits.len() && hits[j] - hits[k] <= tol {
                    j += 1;
                }
                if j - k > 1 && inside(hits[k] - step) != inside(hits[j - 1] + step) {
                    offsets.push(hits[k]);
                } else {
                    offsets.extend_from_slice(&hits[k..j]);
                }
                k = j;
            }
            // the plate's stretch of material nearest the joint, the ray going in and out in
            // turn from beyond it (SM18: a box's far wall 118 mm across is not beside a let-in lid)
            let off = |&(a, b): &(f64, f64)| if a <= 0.0 && 0.0 <= b { 0.0 } else { a.abs().min(b.abs()) };
            let pairs = offsets.chunks(2).map(|c| (c[0], c[1]));
            let nearest = if offsets.len().is_multiple_of(2) {
                pairs.min_by(|x, y| off(x).total_cmp(&off(y)))
            } else {
                // (a ray along a flat face goes into, or touches, the bend that face runs into with a hit too
                // many or too few: of the stretches not in the air, the thinnest at the joint. A sheet's end
                // level with its own flange was read 61 mm wide, "4.00 mm into each other", B40-13)
                let solid = |&(a, b): &(f64, f64)| b - a > tol && p.body.contains(add(from, scale(s, far + (a + b) / 2.0)).into());
                let stretches = offsets.windows(2).map(|w| (w[0], w[1])).filter(solid);
                let key = |x: &(f64, f64)| (if off(x) <= tol { 0.0 } else { off(x) }, x.1 - x.0);
                stretches.min_by(|x, y| key(x).0.total_cmp(&key(y).0).then(key(x).1.total_cmp(&key(y).1)))
            };
            let (lo, hi) = nearest.unwrap_or_else(|| {
                (offsets.iter().copied().fold(f64::INFINITY, f64::min), offsets.iter().copied().fold(f64::NEG_INFINITY, f64::max))
            });
            if hi - lo > tol {
                met[i] = true;
                spans.push((lo, hi));
            } else if missing.is_none() {
                missing = Some(i);
            }
        }
        match missing {
            None => return Ok(spans),
            Some(plate) if depth * 4.0 > far => {
                return Err(EdgeRefusal::NotAlongside { plate: met.iter().position(|met| !met).unwrap_or(plate) });
            }
            Some(_) => depth *= 4.0,
        }
    }
}

/// `piece` moved by `by`.
fn moved(piece: &SeamPiece, by: [f64; 3]) -> SeamPiece {
    match *piece {
        SeamPiece::Line { to } => SeamPiece::Line { to: add(to, by) },
        SeamPiece::Arc { center, to, turn } => SeamPiece::Arc { center: add(center, by), to: add(to, by), turn },
    }
}

fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
    Curve::Line { start, end }
}

/// How near the ends of two runs of an edge weld lie where the runs meet (mm).
const MEET: f64 = 0.05;

/// One run of an edge weld laid along a flush joint, for [`edge_welds_joined`]: its weld, the
/// run's two ends (the joint's path), the way out of the plates' ends there (the joint's
/// `air`; along round ends, at the start) and the arc it turns along (the joint's `arc`).
#[derive(Debug, Clone)]
pub struct EdgeRun {
    pub edge: Edge,
    pub path: [[f64; 3]; 2],
    pub normal: [f64; 3],
    pub arc: Option<solidcraft_kernel::RunArc>,
}

/// For each of the runs `paths` (their two ends), whether its start and its end are free: no
/// other run starts or ends there. An end shape belongs at a weld's free ends only; runs with no
/// free end close a loop (all around).
pub fn free_ends(paths: &[[[f64; 3]; 2]]) -> Vec<[bool; 2]> {
    let met = |i: usize, p: [f64; 3]| paths.iter().enumerate().any(|(j, q)| j != i && q.iter().any(|e| apart(*e, p) <= MEET));
    paths.iter().enumerate().map(|(i, p)| [!met(i, p[0]), !met(i, p[1])]).collect()
}

/// How far `a` is from `b`.
fn apart(a: [f64; 3], b: [f64; 3]) -> f64 {
    crate::weld_seam::len(crate::weld_seam::sub(a, b))
}

/// How two runs of an edge weld meet at an end they share.
enum Meeting {
    /// Not as one weld: they stay two.
    Apart,
    /// In line, or in an inside corner where each cap runs into the other: joined as they are.
    Touching,
    /// Over the plates' corner: joined by the cap's section turned about it, or (sharp) by both
    /// caps run on to the corner's mitre; how it was built, and by how much (radians) the run turns there.
    Turned(Vec<Body>, EdgeCorner, f64),
}

/// The welds of `runs`, those that meet end to end joined into one weld that runs round the
/// plates' corner (the top of two plates standing face to face, then down their side): there the
/// corner is turned as `corner` says (the one cap's end turned about the corner over to the other
/// cap's, or both caps run on to the corner's mitre, covering the plates' square corner), and the
/// caps and the corner are one body. Runs that go on in line are joined as they are. A run that meets no other, or
/// whose corner is not turned or joined by the kernel, stays a weld of its own; a corner wrapped only for being
/// sharp ([`EdgeCorners::wrap_sharp`]) is mitred first, where that joins. Each weld comes
/// with whether it closes a loop: it runs all around and has no free end.
///
/// A cap is joined where it ends square at the shared point: give a run square ends where
/// [`free_ends`] says it goes on.
///
/// # Errors
/// The errors of the kernel calls that read the caps.
pub fn edge_welds_joined(runs: Vec<EdgeRun>, corners: impl Into<EdgeCorners>) -> Result<Vec<(Edge, bool)>> {
    let mut corners = corners.into();
    let Some(home) = far_off(&runs) else { return joined_by(runs, &corners, &united) };
    let to = scale(home, -1.0);
    let near = |run: EdgeRun| -> Result<EdgeRun> {
        Ok(EdgeRun {
            edge: carried(run.edge, to)?,
            path: run.path.map(|p| add(p, to)),
            normal: run.normal,
            arc: run.arc.map(|arc| solidcraft_kernel::RunArc { centre: add(arc.centre, to), ..arc }),
        })
    };
    for (at, _) in &mut corners.at {
        *at = add(*at, to);
    }
    let runs = runs.into_iter().map(near).collect::<Result<Vec<_>>>()?;
    let welds = joined_by(runs, &corners, &united)?;
    welds.into_iter().map(|(edge, closed)| Ok((carried(edge, home)?, closed))).collect()
}

/// [`home_of`] `runs`, if any of them meet. The kernel refuses a union far off that it makes near the origin (ED19: four
/// half round caps and their turns at x 5400), so such runs are joined there. None: joined where they are.
fn far_off(runs: &[EdgeRun]) -> Option<[f64; 3]> {
    let paths: Vec<[[f64; 3]; 2]> = runs.iter().map(|r| r.path).collect();
    if free_ends(&paths).iter().all(|free| *free == [true, true]) {
        return None;
    }
    home_of(&paths.concat())
}

/// Where `points` lie, in whole mm (so that points move there and back without rounding), if that is farther from the
/// origin than they are apart.
pub(crate) fn home_of(points: &[[f64; 3]]) -> Option<[f64; 3]> {
    let of = |k: usize, pick: fn(f64, f64) -> f64, from: f64| points.iter().fold(from, |m, p| pick(m, p[k]));
    let low = [0, 1, 2].map(|k| of(k, f64::min, f64::INFINITY));
    let long = [0, 1, 2].map(|k| of(k, f64::max, f64::NEG_INFINITY) - low[k]);
    let most = |v: [f64; 3]| v.into_iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    (most(low) > most(long)).then(|| low.map(f64::round)).filter(|home| most(*home) > 0.0)
}

/// `body` moved by `by`; its faces and edges keep their order.
pub(crate) fn moved_body(body: &Body, by: [f64; 3]) -> Result<Body> {
    Ok(solidcraft_kernel::transform_matrix(body, affine::translation(by)?)?)
}

/// `edge` moved by `by`, the points its notices name with it; its faces keep their order.
fn carried(edge: Edge, by: [f64; 3]) -> Result<Edge> {
    let notices = edge.notices.into_iter().map(|n| match n {
        EdgeNotice::Corner { at, rounds, corner } => EdgeNotice::Corner { at: add(at, by), rounds, corner },
        EdgeNotice::Sharp { at, slope } => EdgeNotice::Sharp { at: add(at, by), slope },
        n => n,
    });
    Ok(Edge { body: moved_body(&edge.body, by)?, notices: notices.collect() })
}

/// `bodies` as one. (A one-call union the kernel refuses is tried two at a time, as a cornered cap's pieces are.)
fn united(bodies: &[&Body]) -> std::result::Result<Body, KernelError> {
    solidcraft_kernel::union_all(bodies).or_else(|e| one_by_one(bodies)?.ok_or(e))
}

/// [`edge_welds_joined`], each weld's caps and corners made one body by `unite`.
fn joined_by(
    runs: Vec<EdgeRun>,
    corners: &EdgeCorners,
    unite: &dyn Fn(&[&Body]) -> std::result::Result<Body, KernelError>,
) -> Result<Vec<(Edge, bool)>> {
    let n = runs.len();
    // each run's group (named by the first run in it), its ends that go on into another run,
    // and the turns, each with a run of its group, and the corners turned, told (pg2 W2)
    let mut group: Vec<usize> = (0..n).collect();
    let mut joined = vec![[false; 2]; n];
    let mut turns: Vec<(usize, Body)> = Vec::new();
    let mut told: Vec<(usize, EdgeNotice)> = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            for (ei, ej) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let at = runs[i].path[ei];
                if joined[i][ei] || joined[j][ej] || apart(at, runs[j].path[ej]) > MEET {
                    continue;
                }
                match meeting(&runs[i], ei, &runs[j], ej, corners)? {
                    Meeting::Apart => continue,
                    Meeting::Touching => {}
                    Meeting::Turned(made, corner, angle) => {
                        turns.extend(made.into_iter().map(|turn| (i, turn)));
                        told.extend(corner_told(at, angle, corner, false).into_iter().map(|notice| (i, notice)));
                    }
                }
                joined[i][ei] = true;
                joined[j][ej] = true;
                let (keep, gone) = (group[i].min(group[j]), group[i].max(group[j]));
                for g in &mut group {
                    if *g == gone {
                        *g = keep;
                    }
                }
            }
        }
    }
    // a run round a whole disc or hole closes on itself
    let rings: Vec<bool> = runs.iter().map(|r| round::whole_turn(r.arc, r.path)).collect();
    let mut runs: Vec<Option<EdgeRun>> = runs.into_iter().map(Some).collect();
    let mut out = Vec::new();
    for (g, &first) in group.iter().enumerate() {
        if first != g {
            continue;
        }
        let members: Vec<usize> = (0..n).filter(|&i| group[i] == g).collect();
        let welds: Vec<EdgeRun> = members.iter().filter_map(|&i| runs.get_mut(i).and_then(Option::take)).collect();
        let (mine, rest): (Vec<(usize, Body)>, Vec<(usize, Body)>) = turns.into_iter().partition(|(i, _)| group[*i] == g);
        turns = rest;
        let (corners_told, rest): (Vec<(usize, EdgeNotice)>, Vec<(usize, EdgeNotice)>) = told.into_iter().partition(|(i, _)| group[*i] == g);
        told = rest;
        if welds.len() < 2 {
            out.extend(welds.into_iter().map(|r| (r.edge, rings[g])));
            continue;
        }
        let closed = members.iter().all(|&i| joined[i] == [true, true]);
        let bodies: Vec<&Body> = welds.iter().map(|r| &r.edge.body).chain(mine.iter().map(|(_, turn)| turn)).collect();
        match unite(&bodies) {
            Ok(body) => {
                let notices = welds.into_iter().flat_map(|r| r.edge.notices).chain(corners_told.into_iter().map(|(_, n)| n)).collect();
                out.push((Edge { body, notices }, closed));
            }
            Err(_) => {
                // corners wrapped only for being sharp: mitred, where that joins them
                let unasked = |n: &EdgeNotice| matches!(n, EdgeNotice::Corner { at, corner: EdgeCorner::Wrap, .. } if corners.mitred_unasked(*at));
                if corners.wrap_sharp
                    && corners_told.iter().any(|(_, n)| unasked(n))
                    && let Ok(mut mitred) = joined_by(welds.clone(), &EdgeCorners { wrap_sharp: false, ..corners.clone() }, unite)
                    && mitred.len() == 1
                {
                    out.append(&mut mitred);
                    continue;
                }
                // the kernel does not join them: each is shown as it is, the turns between them, and the corners
                // are told all the same, so that they can be clicked
                let mut apart: Vec<(Edge, bool)> = welds.into_iter().map(|r| (r.edge, false)).collect();
                if let Some((first, _)) = apart.first_mut() {
                    first.notices.extend(corners_told.into_iter().map(|(_, n)| n));
                }
                out.append(&mut apart);
                out.extend(mine.into_iter().map(|(_, body)| (Edge { body, notices: Vec::new() }, false)));
            }
        }
    }
    Ok(out)
}

/// How run `a`'s end `ea` and run `b`'s end `eb`, at one point, meet, a corner there turned as `corners` say.
fn meeting(a: &EdgeRun, ea: usize, b: &EdgeRun, eb: usize, corners: &EdgeCorners) -> Result<Meeting> {
    // unit directions with a dot product past this run the same way
    const SAME: f64 = 0.9999;
    // and with one this near zero are square to each other
    const SQUARE: f64 = 1e-3;
    let dot = |u: [f64; 3], v: [f64; 3]| affine::distance_along([0.0; 3], u, v);
    let at = a.path[ea];
    // each cap's own way up, how far its foot lies off the run, and the way out of its end: both end
    // square at the point (an end shaped back from it does not reach the other)
    let (Some(ra), Some(rb)) = (round::run_end(a, ea)?, round::run_end(b, eb)?) else { return Ok(Meeting::Apart) };
    let (na, lift, out_a, end_a) = (ra.up, ra.lift, ra.out, ra.face);
    let (nb, out_b, end_b) = (rb.up, rb.out, rb.face);
    if dot(na, nb) > SAME {
        // on the same end faces: one weld only where the runs go on in line
        return Ok(if dot(out_a, out_b) < -SAME { Meeting::Touching } else { Meeting::Apart });
    }
    let (over_a, over_b) = (dot(nb, out_a), dot(na, out_b));
    if over_a < -SQUARE && over_b < -SQUARE {
        // an inside corner: each cap runs into the other
        return Ok(Meeting::Touching);
    }
    // an outside corner, the cap standing on the plates' ends there: else no turn
    let outside = over_a > SQUARE && over_b > SQUARE;
    if !outside || lift.abs() > MEET {
        return Ok(Meeting::Apart);
    }
    // over the plates' corner: the cap's end turned about the line its foot lies on there, from
    // its own way up over to the other cap's
    let cross = |u: [f64; 3], v: [f64; 3]| [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let (turn, along) = (cross(na, nb), cross(na, out_a));
    let (sine, side) = (crate::weld_seam::len(turn), dot(along, turn));
    if side.abs() < SAME * sine {
        // the two ends lean: no turn about the foot takes the one cap over to the other
        return Ok(Meeting::Apart);
    }
    let axis = if side > 0.0 { along } else { scale(along, -1.0) };
    let angle = sine.det_atan2(dot(na, nb));
    let base = add(at, scale(na, lift));
    let corner = corners.built(at, angle);
    if corner != EdgeCorner::Material {
        let profile = outline(&a.edge.body, end_a)?;
        if let Some(turn) = profile.and_then(|profile| profiles::revolve_curves(&profile, base, axis, angle, true, None).ok()) {
            return Ok(Meeting::Turned(vec![turn], corner, angle));
        }
        // (a turn the kernel does not make: the two runs stay as they are, but a corner wrapped only because
        // it is sharp keeps its mitre)
        if corners.of(at) != EdgeCorner::Material {
            return Ok(Meeting::Apart);
        }
    }
    sharp([(&a.edge.body, end_a, out_a), (&b.edge.body, end_b, out_b)], base, axis, angle)
}

/// The sharp corner where two caps meet over the plates' corner (each cap, its end face and the
/// unit way out of it): each cap's end run on past the corner and cut at the corner's mitre, the
/// plane through the foot line (`base`, unit `axis`) halfway between the two ways out, so the two
/// run-ons fill the plates' square corner; the run turns by `turn` radians there. Apart where an end is not
/// one loop or the kernel does not make a run-on.
fn sharp(caps: [(&Body, usize, [f64; 3]); 2], base: [f64; 3], axis: [f64; 3], turn: f64) -> Result<Meeting> {
    let [(_, _, out_a), (_, _, out_b)] = caps;
    let unit = |v: [f64; 3]| scale(v, 1.0 / crate::weld_seam::len(v));
    // the mitre lies along `axis` and halfway between the ways out; each run-on is cut past it
    // on the other's side
    let (halfway, apart_way) = (unit(add(out_a, out_b)), unit(sub(out_a, out_b)));
    // a point `y` up off a cap's foot meets the mitre `y × (up · other's out) / (1 - out_a · out_b)`
    // along its way out: no farther than `y / (1 - out_a · out_b)`
    let slope = 1.0 / (1.0 - affine::distance_along([0.0; 3], out_a, out_b));
    let mut made = Vec::new();
    for (k, (cap, end, out)) in caps.into_iter().enumerate() {
        let Some(profile) = outline(cap, end)? else { return Ok(Meeting::Apart) };
        let reach = profile_reach(&profile, base);
        let run = reach * slope + 1.0;
        let r = run + reach + 1.0;
        if !(run.is_finite() && r <= profiles::MAX_COORD) {
            return Ok(Meeting::Apart);
        }
        let beyond = if k == 0 { apart_way } else { scale(apart_way, -1.0) };
        // (a run-on the kernel does not make: the two runs stay as they are)
        let Ok(run_on) = profiles::extrude_curves(&profile, out, run, true) else { return Ok(Meeting::Apart) };
        made.extend(solidcraft_kernel::boolean(&run_on, &past(base, beyond, axis, halfway, r)?, BoolOp::Cut)?);
    }
    Ok(Meeting::Turned(made, EdgeCorner::Material, turn))
}

/// How far the profile `curves` reach from `from` at most (their lines' ends, arcs' whole
/// circles and NURBS control points bound them).
fn profile_reach(curves: &[Curve], from: [f64; 3]) -> f64 {
    curves.iter().fold(0.0_f64, |m, c| match c {
        Curve::Line { start, end } => m.max(apart(*start, from)).max(apart(*end, from)),
        Curve::Arc { center, radius, .. } => m.max(apart(*center, from) + radius.abs()),
        Curve::Nurbs { points, .. } => points.iter().fold(m, |m, p| m.max(apart([p[0], p[1], p[2]], from))),
    })
}

/// The way the cap `cap` stands up off the plates' ends (unit) and how far its foot lies from
/// `at` along it: read from its lowest flat face that looks back along `normal`. None: it has no
/// such face.
fn foot(cap: &Body, normal: [f64; 3], at: [f64; 3]) -> Result<Option<([f64; 3], f64)>> {
    let mut found: Option<([f64; 3], f64)> = None;
    for f in 0..cap.face_count() {
        let Some(m) = cap.face_plane_normal(f)? else { continue };
        let up = scale(m.value, -1.0);
        if affine::distance_along([0.0; 3], normal, up) < 0.999 * crate::weld_seam::len(normal) {
            continue;
        }
        let Some(l) = cap.face_square_level(f, up.into(), at.into())? else { continue };
        if found.is_none_or(|(_, low)| l.level < low) {
            found = Some((up, l.level));
        }
    }
    Ok(found)
}

/// The way out of the square end of `cap` (standing up along unit `up`) at `at`, its run's other
/// end `from`, and that end's face: along the run's chord, or, round a bend (ED22), where the
/// chord leaves the cap's end at a slant, the normal of the cap's flat end face through `at` that
/// leads on from the chord. None: the cap does not end square there.
fn way_out(cap: &Body, up: [f64; 3], at: [f64; 3], from: [f64; 3]) -> Result<Option<([f64; 3], usize)>> {
    let [_, chord] = affine::orthonormal_axes(up, sub(at, from))?;
    if let Some(face) = end_face(cap, chord, at)? {
        return Ok(Some((chord, face)));
    }
    let dot = |u: [f64; 3], v: [f64; 3]| affine::distance_along([0.0; 3], u, v);
    for f in 0..cap.face_count() {
        let Some(m) = cap.face_plane_normal(f)? else { continue };
        let out = m.value;
        if dot(out, up).abs() > 1e-3 || dot(out, chord) <= 0.0 {
            continue;
        }
        if cap.face_square_level(f, out.into(), at.into())?.is_some_and(|l| l.level.abs() <= MEET) {
            return Ok(Some((out, f)));
        }
    }
    Ok(None)
}

/// The flat face of `cap` square to `out` through `at`: where the cap ends there. None: it has
/// none (its end is shaped, or lies back from the point).
fn end_face(cap: &Body, out: [f64; 3], at: [f64; 3]) -> Result<Option<usize>> {
    for f in 0..cap.face_count() {
        if let Some(l) = cap.face_square_level(f, out.into(), at.into())?
            && l.level.abs() <= MEET
        {
            return Ok(Some(f));
        }
    }
    Ok(None)
}

/// The outline of face `face` of `body` as profile curves, in its loop's order. None: the face is
/// not bounded by one loop of edges, or the kernel gives no curve for one of them.
fn outline(body: &Body, face: usize) -> Result<Option<Vec<Curve>>> {
    let Some(loops) = body.topology().face_loops(face) else { return Ok(None) };
    let [TopoLoop::Edges(edges)] = &loops[..] else { return Ok(None) };
    let mut out = Vec::new();
    for &(edge, _) in edges {
        let Some(edge) = body.edge_exact(edge as usize) else { return Ok(None) };
        out.extend(profiles::curve_pieces(edge.parameters(), edge.interval)?);
    }
    Ok(Some(out))
}

#[cfg(test)]
#[path = "weld_edge_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
