//! Joint plates: the flat layout of a steel plate laid over the members meeting at a frame joint,
//! in the plate's frame with the joint point J at the origin.
//!
//! SolidCraft's joint plate layout (#21885).
//!
//! | Rust                | What it answers                                                       |
//! |---------------------|-----------------------------------------------------------------------|
//! | [`outline`]         | the plate's boundary from the members' directions, widths and reaches |
//! | [`clip_half_plane`] | the part of a boundary of lines and arcs on one side of a line        |
//! | [`holes`]           | the hole centres along each member inside the plate                   |
//! | [`fit_reaches`]     | the shortest reaches that give each member its hole count             |
//! | [`edge_runs`]       | the plate's edge lying on members' faces                              |
//! | [`overhang_runs`]   | members' side edges under the plate, off its edge                     |
//! | [`contact_area`]    | the area of the plate lying on one member's face                      |
//! | [`packer_region`]   | the packer under the plate on one member                              |
//! | [`trim_packer`]     | a packer piece cut back to its member's body                          |
//! | [`hole_loops`]      | the hole circles, clockwise, for subtracting from packers             |
//! | [`plate_region`]    | the plate's boundary less its hole circles                            |
//! | [`joint_frame`]     | J and the plate's frame, where the members' lines meet on a face      |
//! | [`find_joints`]     | every joint in a face's plane: the sets of lines meeting at a point   |
//! | [`axes`]            | a member line's direction at J, through or a branch, and its frame    |
//! | [`laid`]            | the layout member from its body's bounds in that frame                |
//! | [`lifted`]          | a frame moved along its normal: a plate's or a packer's plane         |
//! | [`levels`]          | the plates' heights and ranges and each member's gap under them       |
//! | [`thin_gaps`]       | the gaps too thin for a packer                                        |
//! | [`hole_cuts`]       | each hole's axis and the plate, wall and pilot depths it passes       |
//! | [`bore_point`]      | a point on a hole's bore, within a depth range along its axis         |
//! | [`bevel_tools`]     | the solids that, cut from the plate, bevel its edge along runs        |
//! | [`run_points`]      | a run's pieces as points in 3D at a height, for drawing               |
//! | [`edge_points`]     | a point inside each boundary piece at a height, for picking its edge  |
//!
//! The geometry is SolidCore's, in `cad_geom::plate_layout`: this module holds the plate's
//! choices (its members, the rule values and limits it lays out with, its checks and the words of
//! its refusals) and calls it.
//!
//! This is a layout, as [`super::gusset`] is: it decides at the layout tolerances it documents
//! ([`ARC_TOLERANCE`] = 0.5 mm and the 0.5 mm overhang margin here, and `plate_layout`'s `EPS` =
//! 1e-9 mm), not only at proved bounds. No recursion.

use std::f64::consts::{PI, TAU};

use cad_geom::det;
use cad_geom::plate_layout::{
    self, Arm, BevelJoin, CornerCut, EPS, LineInPlane, OutlineLimits, OutlineRefused, OutlineShape, Strip, any_pair_within, boxes_overlap,
    circle_loops, distances_to, line_at_origin, line_meets_inside, lines_near, lines_pass_near, loop_box, meets_mean, member_frame,
    plane_is_orthonormal, plane_point, seg_distance, seg_length, shared_end, strip_point,
};
use cad_geom::{Aabb2, Aabb3};
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_math::prelude::*;

use crate::{Refused, Result};

/// Most boundary segments a plate outline may carry (the cap of SolidCore's prism profiles).
pub const MAX_SEGMENTS: usize = 8192;

type Point2 = Vec2;
type Point3 = Vec3;

/// An orthonormal 3D frame as arrays: its origin and its x and y axes (the normal is x × y), the
/// [`Plane`] the layout works in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub origin: [f64; 3],
    pub x_axis: [f64; 3],
    pub y_axis: [f64; 3],
}

impl Frame {
    pub fn from_plane(p: &Plane) -> Self {
        Self { origin: p.origin.to_array(), x_axis: p.x.to_array(), y_axis: p.y.to_array() }
    }

    pub fn to_plane(&self) -> Plane {
        Plane { origin: Vec3::from_array(self.origin), x: Vec3::from_array(self.x_axis), y: Vec3::from_array(self.y_axis) }
    }
}

trait Vec3Array: Sized {
    fn to_array(self) -> [f64; 3];
    fn from_array(a: [f64; 3]) -> Self;
}

impl Vec3Array for Vec3 {
    fn to_array(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }
    fn from_array(a: [f64; 3]) -> Self {
        Vec3::new(a[0], a[1], a[2])
    }
}

/// Fewest members a plate joins.
pub const MIN_MEMBERS: usize = 2;
/// Most members a plate joins.
pub const MAX_MEMBERS: usize = 6;
/// Farthest (mm) a plate corner may be from J.
pub const MAX_REACH: f64 = 1500.0;
/// Farthest (mm) a corner may sit off the circle that arc edges follow.
pub const ARC_TOLERANCE: f64 = 0.5;

/// Closest (radians, 1°) two member ends may point around J.
const MIN_GAP: f64 = PI / 180.0;
/// A gap between neighbouring member ends at least this wide (just under 180°) is open: the plate
/// stops at the members on either side of it.
const OPEN: f64 = PI - 1e-6;
/// How far from 1 a member direction's length may be.
const UNIT: f64 = 1e-9;
/// Closest (mm) two pieces of an outline that aren't neighbours may come.
const SIMPLE: f64 = 1e-6;
/// Widest interior angle (radians, 170°) a corner cut-back cuts.
const CUT_ANGLE: f64 = 170.0 * PI / 180.0;
/// The most of the outline to the next cut corner either way that one cut takes.
const CUT_SHARE: f64 = 0.45;
/// Smallest angle (radians, 30°) a plate edge may make on a member's outline, and the smallest
/// centreline deflection below which the connector plate ends are cut square to the member
/// centrelines.
const SHALLOW_ANGLE: f64 = 30.0 * PI / 180.0;

fn invalid(reason: &'static str) -> Refused {
    Refused { operation: "joint_plate", reason }
}

/// One member at the joint, in the plate frame with J at the origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Member {
    /// Unit direction away from J.
    pub dir: Vec2,
    /// Signed offset of the member's real axis from J along the left normal (-dir.y, dir.x).
    pub side: f64,
    /// Width across the plate.
    pub width: f64,
    /// Flat width of the face under the plate (width less the corner radii); `width` for timber.
    pub flat: f64,
    /// Runs past J on both sides (a chord).
    pub through: bool,
    /// Where a branch's body begins along `dir` (0 at J; negative where it runs past J). Ignored
    /// when `through`.
    pub start: f64,
    /// Reach L: the plate corner's distance from J along `dir`.
    pub reach: f64,
    /// Where the body begins and ends along `dir`, which its holes keep inside; `None` where it
    /// isn't known, taken as long as the plate.
    pub ends: Option<(f64, f64)>,
}

impl Member {
    /// The member's body in the plate's plane.
    fn strip(&self) -> Strip {
        Strip { dir: self.dir, side: self.side, width: self.width, start: (!self.through).then_some(self.start) }
    }
}

/// How the outline runs between corners the plate covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edges {
    /// Straight from corner to corner.
    Straight,
    /// One circle through all the corners.
    Arc,
}

/// How the outline is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutlineSpec {
    /// The edges between covered corners.
    pub edges: Edges,
    /// Set-back s (mm) of the outside edges.
    pub setback: f64,
    /// Corner cut-back c (mm).
    pub cutback: f64,
    /// Sharp-corner angle threshold (radians, 0 = disabled). Convex corners strictly sharper than
    /// this angle are cut back by `sharp_cutback` instead of `cutback`.
    pub sharp_angle: f64,
    /// Sharp-corner cut-back (mm) applied to convex corners sharper than `sharp_angle`.
    pub sharp_cutback: f64,
}

/// Something the outline changed from what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// The corners don't sit on one circle: straight edges instead.
    ArcRefused,
    /// The cut-back was limited by a short edge.
    CutbackLimited,
}

/// A plate's boundary and what changed on the way.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    /// The boundary, counter-clockwise. With no set-back or cut-back it starts from the corner of
    /// the lowest ray angle in [0, 2π); a set-back or cut-back may start it elsewhere.
    pub boundary: Loop2,
    /// What the outline changed from what was asked.
    pub notes: Vec<Note>,
}

/// Refuses a member count outside [`MIN_MEMBERS`]`..=`[`MAX_MEMBERS`] and any member with a
/// number that is not finite or out of range.
fn validate(members: &[Member]) -> Result<()> {
    if !(MIN_MEMBERS..=MAX_MEMBERS).contains(&members.len()) {
        return Err(invalid("a plate joins 2 to 6 members"));
    }
    for m in members {
        let numbers = [m.dir.x, m.dir.y, m.side, m.width, m.flat, m.start, m.reach];
        if !numbers.iter().all(|v| v.is_finite()) {
            return Err(invalid("a member number that is not finite"));
        }
        if m.width <= 0.0 {
            return Err(invalid("a member width that is not positive"));
        }
        if m.flat < 0.0 || m.flat > m.width {
            return Err(invalid("a flat width outside 0 to the member width"));
        }
        if (m.dir.length() - 1.0).abs() >= UNIT {
            return Err(invalid("a member direction that is not a unit vector"));
        }
        if m.reach < m.width || m.reach > MAX_REACH {
            return Err(invalid("a reach outside the member width to 1500 mm"));
        }
        if m.side.abs() > MAX_REACH || m.start.abs() > MAX_REACH {
            return Err(invalid("a side or start past 1500 mm from J"));
        }
    }
    Ok(())
}

/// The plate's outline round the members at a joint.
///
/// Each member end is a ray from J. The gap from one ray to the next is covered when it's under
/// 180°, open otherwise. A ray's corner sits on the member's axis where the plate covers both
/// sides of it, and on its outside edge where the plate stops at it. A covered gap is one
/// straight edge, or with arc edges an arc of the one circle through the corners: a corner the
/// plate covers on both sides moves radially onto it, one on an outside edge slides along that
/// edge onto it. An open gap follows both members' outside edges to where they meet, or runs
/// straight from corner to corner when the edges are parallel or meet more than [`MAX_REACH`]
/// plus the widest member's width from J. Corners off one circle, or an outside edge that misses
/// it, keep straight edges and note [`Note::ArcRefused`].
///
/// A set-back clips the outline by each open gap's two outside edges, moved inward by it. A
/// cut-back c then cuts each convex corner of interior angle θ up to 170° by a line between the
/// points c / cos(θ/2) along the outline either side of it, limited to 0.45 of the outline to the
/// next cut corner either way, noting [`Note::CutbackLimited`] when it is. A cut-back or sharp-corner
/// cut-back under 1e-6 mm cuts nothing.
///
/// # Errors
///
/// `InvalidInput` for a member count outside 2 to 6, a number that is not finite or out of
/// range, members pointing within 1° of each other, a negative set-back or cut-back, a set-back
/// of half the narrowest member's width or more, members that leave no plate, and members whose
/// axes sit so far off J that the outline would cross or touch itself (a loop that isn't simple
/// within 1e-6 mm).
pub fn outline(members: &[Member], spec: &OutlineSpec) -> Result<Outline> {
    validate(members)?;
    let OutlineSpec { setback, cutback, sharp_angle, sharp_cutback, .. } = *spec;
    // Written so a NaN refuses too.
    if !(setback >= 0.0 && setback.is_finite() && cutback >= 0.0 && cutback.is_finite()) {
        return Err(invalid("a set-back or cut-back that is negative or not finite"));
    }
    if !((0.0..PI).contains(&sharp_angle) && sharp_angle.is_finite()) {
        return Err(invalid("a sharp corner angle outside 0° to under 180°"));
    }
    if !(sharp_cutback >= 0.0 && sharp_cutback.is_finite()) {
        return Err(invalid("a sharp corner cut-back that is negative or not finite"));
    }
    // A cut-back under the self-crossing tolerance would leave a cut line shorter than it, whose
    // neighbours then count as touching: no cut instead.
    let tiny = |c: f64| if c < SIMPLE { 0.0 } else { c };
    let (cutback, sharp_cutback) = (tiny(cutback), tiny(sharp_cutback));
    let narrowest = members.iter().map(|m| m.width).fold(f64::INFINITY, f64::min);
    if setback >= 0.5 * narrowest {
        return Err(invalid("a set-back of half the narrowest member's width or more"));
    }
    let arms: Vec<Arm> = members.iter().map(|m| Arm { strip: m.strip(), reach: m.reach }).collect();
    let shape = OutlineShape {
        arc: spec.edges == Edges::Arc,
        setback,
        cut: CornerCut { cutback, max_angle: CUT_ANGLE, share: CUT_SHARE, sharp_angle, sharp_cutback },
    };
    let limits = OutlineLimits { max_reach: MAX_REACH, arc_tolerance: ARC_TOLERANCE, open: OPEN, min_gap: MIN_GAP, shallow_angle: SHALLOW_ANGLE };
    let o = plate_layout::plate_outline(&arms, &shape, &limits).map_err(|e| match e {
        OutlineRefused::MembersTooClose => invalid("two members pointing within 1° of each other"),
        OutlineRefused::NoPlate => invalid("members that leave no plate"),
    })?;
    // Corners shifted far sideways can leave the ray-angle order: refuse rather than cross.
    // `None` only where no kernel can decide (the kernel stub build): refuse then too.
    if solidcraft_kernel::affine::loop_crosses_itself(&o.boundary, SIMPLE) != Some(false) {
        return Err(invalid("members offset so far from J that the plate crosses itself"));
    }
    let notes =
        [(o.arc_refused, Note::ArcRefused), (o.cutback_limited, Note::CutbackLimited)].into_iter().filter_map(|(on, n)| on.then_some(n)).collect();
    Ok(Outline { boundary: o.boundary, notes })
}

/// [`plate_layout::clip_half_plane`], after checking its input: the part of `boundary` (lines and
/// arcs) on the side of the line through `origin` that `normal` points away from, where
/// `(p - origin)·normal <= 0`. Empty when what is left bounds no area: no more than `EPS`
/// (1e-9 mm) times its perimeter.
///
/// A concave boundary whose kept side has two parts comes back as one loop of two lobes joined
/// along the line: its area is right, but the loop is not simple. The lobes are not split here;
/// a caller that extrudes the result must check that the loop is simple (a stage-2 obligation).
///
/// `boundary` is a simple loop, as [`outline`] gives; a self-crossing loop is not refused and
/// gives meaningless results, without panicking.
///
/// # Errors
///
/// `InvalidInput` for an `origin` or `normal` that is not finite, a zero `normal`, more than
/// [`MAX_SEGMENTS`] boundary segments, a segment other than a line or an arc (not supported yet),
/// and a boundary number that is not finite or out of range.
pub fn clip_half_plane(boundary: &Loop2, origin: Point2, normal: Vec2) -> Result<Loop2> {
    let n = normal.length();
    // Written so a NaN refuses too.
    if !(origin.x.is_finite() && origin.y.is_finite() && n.is_finite() && n > 0.0) {
        return Err(invalid("a clipping line that is not finite or has no normal"));
    }
    check_boundary(boundary)?;
    Ok(plate_layout::clip_half_plane(boundary, origin, normal))
}

/// Most holes one run of a hole line takes.
pub const MAX_HOLES_PER_RUN: usize = 60;
/// Step (mm) hole lines are sampled in along a member.
const STEP: f64 = 0.5;
/// Slack (mm) in hole comparisons. Keep it equal to `plate_layout::EPS`, the slack of
/// `plate_layout::hole_runs`' hole tests.
const SLACK: f64 = 1e-9;
/// Smallest hole diameter d0 (mm).
const MIN_HOLE: f64 = 1.0;

/// Where across a member a hole centre may sit, either side of its axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Band {
    /// Within the flat face: `flat / 2 - d0 / 2`.
    Flat,
    /// Within the whole width: `width / 2 - d0 / 2`.
    Whole,
    /// Within the whole width less a side distance (timber): `width / 2 - x`.
    WholeLess(f64),
}

impl Band {
    /// How far either side of `m`'s axis the centre of a hole `d0` wide may sit; negative where
    /// none may.
    fn limit(self, m: &Member, d0: f64) -> f64 {
        match self {
            Band::Flat => 0.5 * (m.flat - d0),
            Band::Whole => 0.5 * (m.width - d0),
            Band::WholeLess(x) => 0.5 * m.width - x,
        }
    }

    /// Why a hole `d0` wide can't go on `m` within this band, if it can't: a hole as wide as the
    /// flat face ([`Band::Flat`]) or the member, or wider; or, for [`Band::WholeLess`] (whose
    /// centres may sit on the axis), a side distance over half the member's width, not finite or
    /// under half the hole's diameter. [`holes`] reads only the band's limit, so it leaves a
    /// member without holes only where that is negative; a caller with typed sizes refuses every
    /// misfit by this reason.
    pub fn misfit(self, m: &Member, d0: f64) -> Option<&'static str> {
        let limit = self.limit(m, d0);
        // Written so a NaN misfits too.
        let fits = match self {
            Band::Flat | Band::Whole => limit > 0.0,
            Band::WholeLess(x) => {
                // A side distance under half the hole would let the hole break out of the side.
                if !(x.is_finite() && x >= 0.5 * d0) {
                    return Some("a side distance not finite or under half the hole's diameter");
                }
                limit >= 0.0 && d0 < m.width
            }
        };
        if fits {
            return None;
        }
        Some(match self {
            Band::Flat => "a hole as wide as a member's flat face, or wider",
            Band::Whole => "a hole as wide as a member, or wider",
            Band::WholeLess(_) => "a hole as wide as a member, or a side distance over half a member's width",
        })
    }
}

/// The hole lines along each member.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lines {
    /// One line on the axis.
    One,
    /// Two lines `gauge` apart about the axis, staggered or opposite each other.
    Two {
        /// Distance (mm) between the lines.
        gauge: f64,
        /// Each line's holes half a pitch along from the other's.
        staggered: bool,
    },
}

/// How holes are laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoleSpec {
    /// Hole diameter d0 in the plate.
    pub d0: f64,
    /// The holes' diameter in the members, which [`HoleSpec::band`] holds; `None`: `d0`.
    pub member_d0: Option<f64>,
    /// Least distance from a hole centre to the plate edge.
    pub edge: f64,
    /// Distance between holes along a line.
    pub pitch: f64,
    /// Least distance from a hole centre to another member.
    pub end_clear: f64,
    /// The hole lines.
    pub lines: Lines,
    /// Where across a member hole centres may sit.
    pub band: Band,
}

/// One hole centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hole {
    /// Where it is: `dir · along + n · (side + across)`, `n` the member's left normal.
    pub at: Vec2,
    /// The member it's on.
    pub member: usize,
    /// Its distance from J along the member.
    pub along: f64,
    /// Its offset across the member from the member's real axis.
    pub across: f64,
}

/// Up to [`MAX_HOLES_PER_RUN`] holes `pitch` apart centred in `[lo, hi]`.
fn centred((lo, hi): (f64, f64), pitch: f64) -> Vec<f64> {
    // Capped first, so a capped run stays centred too.
    let k = (((hi - lo) / pitch + SLACK).floor() + 1.0).min(MAX_HOLES_PER_RUN as f64);
    let s0 = 0.5 * (lo + hi) - 0.5 * (k - 1.0) * pitch;
    (0..MAX_HOLES_PER_RUN).map(|i| i as f64).take_while(|&i| i < k).map(|i| s0 + i * pitch).collect()
}

/// Up to [`MAX_HOLES_PER_RUN`] holes `pitch` apart in `[lo, hi]`, aligned to `anchor + i * pitch`.
fn aligned((lo, hi): (f64, f64), anchor: f64, pitch: f64) -> Vec<f64> {
    let first = anchor + pitch * ((lo - SLACK - anchor) / pitch).ceil();
    (0..MAX_HOLES_PER_RUN).map(|i| first + i as f64 * pitch).take_while(|&x| x <= hi + SLACK).collect()
}

/// Up to [`MAX_HOLES_PER_RUN`] holes `pitch` apart in `[lo, hi]`, half a pitch along from the
/// lowest of `placed`, ascending.
fn staggered((lo, hi): (f64, f64), placed: &[f64], pitch: f64) -> Vec<f64> {
    let b = placed.iter().copied().fold(f64::INFINITY, f64::min) + 0.5 * pitch;
    // The lowest of b + i·pitch (any whole i) at or past lo.
    let first = b + pitch * ((lo - SLACK - b) / pitch).ceil();
    (0..MAX_HOLES_PER_RUN).map(|i| first + i as f64 * pitch).take_while(|&x| x <= hi + SLACK).collect()
}

/// Refuses a hole spec with a number that is not finite or out of range.
fn validate_holes(spec: &HoleSpec) -> Result<()> {
    let gauge = match spec.lines {
        Lines::One => 1.0,
        Lines::Two { gauge, .. } => gauge,
    };
    let less = match spec.band {
        Band::WholeLess(x) => x,
        _ => 0.0,
    };
    // Written so a NaN refuses too.
    let member_d0 = spec.member_d0.unwrap_or(spec.d0);
    let positive = [spec.d0, member_d0, spec.pitch, gauge];
    let non_negative = [spec.edge, spec.end_clear, less];
    if !(positive.iter().all(|&v| v > 0.0 && v.is_finite()) && non_negative.iter().all(|&v| v >= 0.0 && v.is_finite())) {
        return Err(invalid("a hole number that is not finite or out of range"));
    }
    // Holes may not overlap, and 1 mm is below any real fastener; this also keeps the hole
    // counts runs are divided into finite.
    if !(spec.d0.min(member_d0) >= MIN_HOLE && spec.pitch >= spec.d0.max(member_d0)) {
        return Err(invalid("a hole under 1 mm or a pitch under the hole diameter"));
    }
    Ok(())
}

/// Tolerance (mm) for recognising a member face's two long side edges parallel to its axis.
const SIDE_TOL: f64 = 1e-2;

/// Validates optional per-member face loops for [`holes_on_faces`].
fn check_member_faces(members: &[Member], faces: &[Vec<Loop2>]) -> Result<()> {
    if faces.is_empty() {
        return Ok(());
    }
    if faces.len() != members.len() {
        return Err(invalid("one face list per member"));
    }
    let total: usize = faces.iter().flat_map(|fs| fs.iter()).map(|lp| lp.segs.len()).sum();
    if total > MAX_SEGMENTS {
        return Err(invalid("member face loops with too many segments"));
    }
    let within = |p: Point2| p.x.is_finite() && p.y.is_finite() && p.x.abs() <= MAX_COORD && p.y.abs() <= MAX_COORD;
    for lp in faces.iter().flat_map(|fs| fs.iter()) {
        if lp.segs.is_empty() || !lp.segs.iter().all(|s| within(s.start()) && within(s.end())) {
            return Err(invalid("a member face loop not finite or past 1e6 mm"));
        }
    }
    Ok(())
}

/// Whether two member face sets share interior area (untrimmed overlapping members).
fn faces_overlap(a: &[Loop2], b: &[Loop2]) -> bool {
    let ba: Vec<Option<Aabb2>> = a.iter().map(loop_box).collect();
    let bb: Vec<Option<Aabb2>> = b.iter().map(loop_box).collect();
    a.iter().zip(&ba).any(|(la, ab)| {
        let Some(ab) = ab else { return false };
        let mut ra: Option<Region2> = None;
        b.iter().zip(&bb).any(|(lb, bb)| {
            let Some(bb) = bb else { return false };
            if !boxes_overlap(ab, bb, 1e-4) {
                return false;
            }
            let ra = ra.get_or_insert_with(|| Region2 { outer: la.clone(), holes: Vec::new() });
            let rb = Region2 { outer: lb.clone(), holes: Vec::new() };
            solidcraft_kernel::regions_overlap(ra, &rb, 1e-4) == Some(true)
        })
    })
}

/// Reach-independent face preprocessing shared across [`holes_on_faces`] and the search loop of
/// [`fit_reaches_on_faces`].
struct HolePrep {
    joint_ends: Vec<Vec<Seg2>>,
    far_ends: Vec<Vec<Seg2>>,
    overlaps: Vec<Vec<bool>>,
}

fn prep_holes(members: &[Member], faces: &[Vec<Loop2>]) -> HolePrep {
    let face_of = |i: usize| -> &[Loop2] { faces.get(i).map_or(&[][..], Vec::as_slice) };
    let joint_ends: Vec<Vec<Seg2>> = members
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let face = face_of(i);
            if face.is_empty() { Vec::new() } else { plate_layout::face_joint_ends(&m.strip(), face, SIDE_TOL).0 }
        })
        .collect();
    let far_ends: Vec<Vec<Seg2>> = members.iter().enumerate().map(|(i, m)| plate_layout::face_far_ends(&m.strip(), face_of(i), SIDE_TOL)).collect();
    let n = members.len();
    let mut overlaps = vec![vec![false; n]; n];
    for i in 0..n {
        let fi = face_of(i);
        if fi.is_empty() {
            continue;
        }
        for j in (i + 1)..n {
            let fj = face_of(j);
            if !fj.is_empty() && faces_overlap(fi, fj) {
                if let Some(cell) = overlaps.get_mut(i).and_then(|row| row.get_mut(j)) {
                    *cell = true;
                }
                if let Some(cell) = overlaps.get_mut(j).and_then(|row| row.get_mut(i)) {
                    *cell = true;
                }
            }
        }
    }
    HolePrep { joint_ends, far_ends, overlaps }
}

/// The hole centres along each member inside `boundary`.
///
/// A centre is valid inside the boundary, at least `edge` from it and at least `end_clear` from
/// every other member's body (a through member ignores branches). Each hole line, `[0]` for one
/// and `[gauge / 2, -gauge / 2]` for two, is skipped past the band; it is sampled every 0.5 mm
/// along the member, over `±(reach + width)` for a through member and `[start.min(0), reach + width]`
/// for a branch, and consecutive valid samples join into runs; a branch without faces keeps its
/// centres `edge` from its own end, and every member from the far ends of its body
/// ([`Member::ends`]). A branch keeps only its farthest run. Holes are centred in
/// each run. Opposite lines share their holes centred on their overlap (and aligned on the same
/// pitch where one line runs further); staggered lines fill each run of the shorter line first,
/// and each run of the other line takes its holes half a pitch along from one of them: the one it
/// overlaps most, or else the nearest, ties to the lower; a hole there that comes within half a
/// pitch along of a hole of another source run (of another phase) is dropped. Runs end on the
/// 0.5 mm sampling grid, so every centre placed is tested again ([`plate_layout::hole_point_valid`]
/// and the face tests) and dropped if it fails. At most [`MAX_HOLES_PER_RUN`] per run. Holes are
/// listed member by member, as placed.
///
/// `boundary` is a simple loop, as [`outline`] gives; a self-crossing loop is not refused and
/// gives meaningless results, without panicking.
///
/// # Errors
///
/// `InvalidInput` for a member count or member number [`outline`] refuses, a hole number that is
/// not finite, a `d0` under 1 mm, a `pitch` under `d0`, a `gauge` not positive, a negative
/// `edge`, `end_clear` or side distance, more than [`MAX_SEGMENTS`] boundary segments, a
/// segment other than a line or an arc (not supported yet), and a boundary number that is not
/// finite or out of range.
pub fn holes(members: &[Member], boundary: &Loop2, spec: &HoleSpec) -> Result<Vec<Hole>> {
    holes_on_faces(members, &[], boundary, spec)
}

/// [`holes`], using each member's actual trimmed/mitred/coped top-face loops when supplied.
///
/// When a member carries face loops (`faces[mi]` non-empty), a hole centre must lie inside its
/// face and stay at least `edge` and `end_clear` from that face's cut end edges (non-side
/// edges) toward the joint, and `edge` from those away from it; other members with disjoint faces (trimmed/coped away) do not project phantom overlap
/// onto `mi`, while overlapping (untrimmed) members still enforce `end_clear`.
///
/// `boundary` is a simple loop, as [`outline`] gives; a self-crossing loop is not refused and
/// gives meaningless results, without panicking.
pub fn holes_on_faces(members: &[Member], faces: &[Vec<Loop2>], boundary: &Loop2, spec: &HoleSpec) -> Result<Vec<Hole>> {
    validate(members)?;
    validate_holes(spec)?;
    check_boundary(boundary)?;
    check_member_faces(members, faces)?;
    let prep = prep_holes(members, faces);
    Ok(holes_with_prep(members, faces, &prep, boundary, spec, None))
}

/// Core hole placement using precomputed face ends and pairwise overlaps. When `only_member` is
/// `Some(i)`, computes holes only for member `i` (used inside [`fit_reaches_on_faces`]).
fn holes_with_prep(
    members: &[Member],
    faces: &[Vec<Loop2>],
    prep: &HolePrep,
    boundary: &Loop2,
    spec: &HoleSpec,
    only_member: Option<usize>,
) -> Vec<Hole> {
    let HoleSpec { d0, member_d0, edge, pitch, end_clear, lines, band } = *spec;
    let (offs, staggered_lines) = match lines {
        Lines::One => (vec![0.0], false),
        Lines::Two { gauge, staggered } => (vec![0.5 * gauge, -0.5 * gauge], staggered),
    };
    let face_of = |i: usize| -> &[Loop2] { faces.get(i).map_or(&[][..], Vec::as_slice) };
    let joint_ends = &prep.joint_ends;
    let overlaps = &prep.overlaps;
    let mut out = Vec::new();
    for (mi, m) in members.iter().enumerate() {
        if only_member.is_some_and(|want| want != mi) {
            continue;
        }
        let strip = m.strip();
        let at = |along: f64, across: f64| strip_point(&strip, along, across);
        let band_lim = band.limit(m, member_d0.unwrap_or(d0));
        let my_faces = face_of(mi);
        let my_ends = joint_ends.get(mi).map_or(&[][..], Vec::as_slice);
        let my_far_ends = prep.far_ends.get(mi).map_or(&[][..], Vec::as_slice);
        // A through member ignores branches. On its own face, a member also ignores the others
        // whose faces don't overlap it (trimmed or coped away).
        let others: Vec<Strip> = members
            .iter()
            .enumerate()
            .filter(|&(qi, q)| qi != mi && (q.through || !m.through))
            .filter(|&(qi, _)| {
                my_faces.is_empty() || face_of(qi).is_empty() || overlaps.get(mi).and_then(|row| row.get(qi)).copied().unwrap_or(false)
            })
            .map(|(_, q)| q.strip())
            .collect();
        // `edge` from the body's own far ends, as from any edge.
        let on_body = |along: f64| m.ends.is_none_or(|(lo, hi)| along <= hi - edge + SLACK && (!m.through || along >= lo + edge - SLACK));
        let keep = |along: f64, p: Point2| {
            if !on_body(along) {
                return false;
            }
            if my_faces.is_empty() {
                // A branch keeps `edge` from its own end, as from any edge.
                m.through || along >= m.start + edge - SLACK
            } else {
                my_faces.iter().any(|lp| lp.contains(p))
                    // A far end cut on a slant ends short of the body's box.
                    && my_far_ends.iter().all(|s| s.distance_to(p) >= edge - SLACK)
                    // The cut ends are the tube's own end (`edge`) and stand in for the member
                    // trimmed away beside it (`end_clear`).
                    && my_ends.iter().all(|s| s.distance_to(p) >= edge.max(end_clear) - SLACK)
            }
        };
        let r = m.reach + m.width;
        let lo = if m.through { -r } else { m.start.min(0.0) };
        // Runs end on the 0.5 mm grid (the approved prototype's values), so `place` tests every
        // centre again. At most 4·1500/0.5 + 1 samples (validate).
        let samples = ((r - lo) / STEP + SLACK).floor() as usize + 1;
        let runs: Vec<Vec<(f64, f64)>> = offs
            .iter()
            .map(|&o| {
                if o.abs() > band_lim + SLACK {
                    return Vec::new();
                }
                let mut runs = plate_layout::hole_runs(&strip, o, lo, STEP, samples, boundary, edge, &others, end_clear, keep);
                if !m.through {
                    // Runs ascend, so the last reaches farthest.
                    runs = runs.pop().into_iter().collect();
                }
                runs
            })
            .collect();
        let fill = |run: (f64, f64)| centred(run, pitch);
        // A centre between two valid samples may still be in a notch narrower than the grid.
        let mut place = |o: f64, alongs: &[f64]| {
            let valid = |h: &Hole| keep(h.along, h.at) && plate_layout::hole_point_valid(h.at, boundary, edge, &others, end_clear);
            out.extend(alongs.iter().map(|&along| Hole { at: at(along, o), member: mi, along, across: o }).filter(valid));
        };
        let line = |k: usize| runs.get(k).map_or(&[][..], Vec::as_slice);
        let off = |k: usize| offs.get(k).copied().unwrap_or(0.0);
        match (offs.len(), staggered_lines) {
            (1, _) => {
                for &run in line(0) {
                    place(off(0), &fill(run));
                }
            }
            (_, false) if m.through => {
                for &(a0, a1) in line(0) {
                    for &(b0, b1) in line(1) {
                        let (lo, hi) = (a0.max(b0), a1.min(b1));
                        if hi >= lo {
                            let alongs = centred((lo, hi), pitch);
                            place(off(0), &alongs);
                            place(off(1), &alongs);
                        }
                    }
                }
            }
            (_, false) => match (line(0).first(), line(1).first()) {
                (Some(&(a0, a1)), Some(&(b0, b1))) => {
                    let (lo, hi) = (a0.max(b0), a1.min(b1));
                    if hi >= lo {
                        let shared = centred((lo, hi), pitch);
                        if let Some(&anchor) = shared.first() {
                            place(off(0), &aligned((a0, a1), anchor, pitch));
                            place(off(1), &aligned((b0, b1), anchor, pitch));
                        }
                    } else {
                        place(off(0), &centred((a0, a1), pitch));
                        place(off(1), &centred((b0, b1), pitch));
                    }
                }
                _ => {
                    for k in 0..2 {
                        for &(lo, hi) in line(k) {
                            place(off(k), &centred((lo, hi), pitch));
                        }
                    }
                }
            },
            (_, true) => {
                let total = |k: usize| line(k).iter().map(|(lo, hi)| hi - lo).sum::<f64>();
                let (sk, lk) = if total(0) <= total(1) { (0, 1) } else { (1, 0) };
                let sources: Vec<((f64, f64), Vec<f64>)> = line(sk).iter().map(|&run| (run, fill(run))).collect();
                for (_, alongs) in &sources {
                    place(off(sk), alongs);
                }
                // A run beside a second source run of another phase drops what comes within half a
                // pitch of it.
                let apart = |x: &f64| sources.iter().flat_map(|(_, a)| a).all(|&p| (x - p).abs() >= 0.5 * pitch - SLACK);
                for &(b0, b1) in line(lk) {
                    // One phase per run: from the source run overlapping it most, or else the
                    // nearest (a negative overlap is the gap), ties to the lower run.
                    let overlap = |&((a0, a1), _): &&((f64, f64), Vec<f64>)| a1.min(b1) - a0.max(b0);
                    let beside = sources.iter().filter(|(_, a)| !a.is_empty()).reduce(|best, s| if overlap(&s) > overlap(&best) { s } else { best });
                    match beside {
                        Some((_, alongs)) => {
                            let kept: Vec<f64> = staggered((b0, b1), alongs, pitch).into_iter().filter(apart).collect();
                            place(off(lk), &kept);
                        }
                        None => place(off(lk), &fill((b0, b1))),
                    }
                }
            }
        }
    }
    out
}

/// Step (mm) a reach climbs by while it looks for its holes.
const FIT_UP: f64 = 20.0;
/// Step (mm) a reach comes back down by, and the multiple each reach starts on.
const FIT_DOWN: f64 = 5.0;
/// Most climbs: the smallest start, 5 mm, reaches [`MAX_REACH`] in 75.
const FIT_UPS: usize = 75;
/// Most steps back: the reach 20 mm down already fell short.
const FIT_DOWNS: usize = 4;

/// Fitted reaches, and the members that can't get their holes within [`MAX_REACH`] and their own
/// length.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    /// Each member's reach, in member order.
    pub reaches: Vec<f64>,
    /// The members short of their holes on the plate laid out with `reaches`, ascending: at
    /// their cap, or below it where another member's reach took holes the fit had found.
    pub short: Vec<usize>,
}

/// The shortest reaches (5 mm steps) that give each member at least `counts[i]` holes.
///
/// Two passes over the members in order, since a member's reach moves its neighbours' edges.
/// Each member starts at its width rounded up to 5 mm and climbs 20 mm at a time, capped at
/// [`MAX_REACH`] and at its body's far end ([`Member::ends`]) rounded up to 5 mm, until the plate
/// laid out by `outline_spec` and `hole_spec` gives it its count; it then steps back 5 mm while
/// the count holds and the reach stays at least its width; a member that never gets its count
/// stays at that cap. A later member's climb can take an earlier member's holes, so each member short on the plate the reaches then give climbs once more, and
/// `short` lists the members short of their count on the plate the returned reaches give (one
/// may sit below its cap). A reach whose plate [`outline`] or [`holes`] refuses gives that
/// member no holes.
///
/// # Errors
///
/// `InvalidInput` for anything [`outline`] or [`holes`] refuses with the members as given,
/// `counts` not one per member, and a count over [`MAX_HOLES_PER_RUN`].
pub fn fit_reaches(members: &[Member], outline_spec: &OutlineSpec, hole_spec: &HoleSpec, counts: &[usize]) -> Result<Fit> {
    fit_reaches_on_faces(members, &[], outline_spec, hole_spec, counts)
}

/// [`fit_reaches`], using each member's actual top-face loops when supplied ([`holes_on_faces`]).
pub fn fit_reaches_on_faces(
    members: &[Member],
    faces: &[Vec<Loop2>],
    outline_spec: &OutlineSpec,
    hole_spec: &HoleSpec,
    counts: &[usize],
) -> Result<Fit> {
    let initial = outline(members, outline_spec)?;
    validate(members)?;
    validate_holes(hole_spec)?;
    check_boundary(&initial.boundary)?;
    check_member_faces(members, faces)?;
    if counts.len() != members.len() {
        return Err(invalid("not one hole count per member"));
    }
    if counts.iter().any(|&n| n > MAX_HOLES_PER_RUN) {
        return Err(invalid("a hole count over 60"));
    }
    // Precompute face ends and pairwise overlaps once (they do not depend on reach) and only
    // sample the single member whose reach is being tuned on each step.
    let prep = prep_holes(members, faces);
    let count = |ms: &[Member], i: usize| {
        outline(ms, outline_spec).map(|o| holes_with_prep(ms, faces, &prep, &o.boundary, hole_spec, Some(i)).len()).unwrap_or(0)
    };
    let set = |ms: &mut [Member], i: usize, reach: f64| {
        if let Some(m) = ms.get_mut(i) {
            m.reach = reach;
        }
    };
    let climb = |ms: &mut [Member], i: usize, n: usize| {
        let width = ms.get(i).map_or(MAX_REACH, |m| m.width);
        let up = |x: f64| ((x / FIT_DOWN).ceil() * FIT_DOWN).min(MAX_REACH);
        let mut reach = up(width);
        // Past its body's end a member gains no holes, only bare plate.
        let most = ms.get(i).and_then(|m| m.ends).map_or(MAX_REACH, |(a, b)| up(b.max(-a)).max(reach));
        set(ms, i, reach);
        for _ in 0..FIT_UPS {
            if reach >= most || count(ms, i) >= n {
                break;
            }
            reach = (reach + FIT_UP).min(most);
            set(ms, i, reach);
        }
        if count(ms, i) < n {
            return;
        }
        for _ in 0..FIT_DOWNS {
            if reach - FIT_DOWN < width {
                break;
            }
            set(ms, i, reach - FIT_DOWN);
            if count(ms, i) < n {
                set(ms, i, reach);
                break;
            }
            reach -= FIT_DOWN;
        }
    };
    let mut ms = members.to_vec();
    for _pass in 0..2 {
        for (i, &n) in counts.iter().enumerate() {
            climb(&mut ms, i, n);
        }
    }
    // A later member's climb can take an earlier member's holes: refit, once, each member short on
    // the reaches as they stand, then count every member on the reaches returned.
    for (i, &n) in counts.iter().enumerate() {
        if count(&ms, i) < n {
            climb(&mut ms, i, n);
        }
    }
    let short = counts.iter().enumerate().filter(|&(i, &n)| count(&ms, i) < n).map(|(i, _)| i).collect();
    Ok(Fit { reaches: ms.iter().map(|m| m.reach).collect(), short })
}

/// A run of the plate's edge lying on members' faces.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeRun {
    /// Its pieces, in boundary order, each ending within 1e-9 mm of where the next starts.
    pub segs: Vec<Seg2>,
    /// Its length.
    pub length: f64,
    /// Whether it is the whole boundary.
    pub closed: bool,
}

/// The plate's edge on members' faces: the runs, and each member's length of them.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeRuns {
    /// The runs, in boundary order from the first piece of edge on no member.
    pub runs: Vec<EdgeRun>,
    /// The length of edge on each member, in member order.
    pub per_member: Vec<f64>,
}

/// A run of a member's side edge under the plate's overhang.
#[derive(Clone, Debug, PartialEq)]
pub struct OverhangRun {
    /// The run, along the side edge.
    pub seg: Seg2,
    /// Its length.
    pub length: f64,
    /// The member it is on.
    pub member: usize,
}

/// Closest (mm) to the plate's edge an overhang run comes: nearer, the edge sits on the member's
/// side.
const OVERHANG_CLEAR: f64 = 0.5;

/// Refuses a boundary of more than [`MAX_SEGMENTS`] segments, of segments other than lines and
/// arcs, or with a number that is not finite or out of range: a line end, an arc's centre, a
/// radius not positive, a start, or a sweep of more than a turn.
fn check_boundary(boundary: &Loop2) -> Result<()> {
    if boundary.segs.len() > MAX_SEGMENTS {
        return Err(invalid("a boundary of too many segments"));
    }
    if !boundary.segs.iter().all(|s| matches!(s, Seg2::Line { .. } | Seg2::Arc { .. })) {
        return Err(invalid("not supported yet: a boundary of segments other than lines and arcs"));
    }
    if !boundary.segs.iter().all(seg_ok) {
        return Err(invalid("a boundary number that is not finite or out of range"));
    }
    Ok(())
}

/// Whether `seg` is a line with finite ends or an arc with a finite centre and start, a finite
/// positive radius and a sweep of at most a turn.
fn seg_ok(seg: &Seg2) -> bool {
    let finite = |p: Point2| p.x.is_finite() && p.y.is_finite();
    // Written so a NaN refuses too.
    match *seg {
        Seg2::Line { a, b } => finite(a) && finite(b),
        Seg2::Arc { center, radius, start, sweep } => {
            finite(center) && radius.is_finite() && radius > 0.0 && start.is_finite() && sweep.abs() <= TAU + EPS
        }
        _ => false,
    }
}

/// The parts of the plate's edge lying on a member's face; a point on several faces counts for
/// the lowest member.
///
/// Each boundary segment is cut where it crosses any member's side edges or a branch's start
/// line, and a piece is on a member when its midpoint is in that member's region. Consecutive
/// pieces on members join into runs, round past the boundary's start; the runs are listed from
/// the first piece on no member, and a boundary on members all the way round is one closed run.
///
/// `boundary` is a simple loop, as [`outline`] gives; a self-crossing loop is not refused and
/// gives meaningless results, without panicking.
///
/// # Errors
///
/// `InvalidInput` for a member count or member number [`outline`] refuses, more than
/// [`MAX_SEGMENTS`] boundary segments, a segment other than a line or an arc (not supported yet),
/// and a boundary number that is not finite or out of range.
pub fn edge_runs(members: &[Member], boundary: &Loop2) -> Result<EdgeRuns> {
    validate(members)?;
    check_boundary(boundary)?;
    let strips: Vec<Strip> = members.iter().map(Member::strip).collect();
    let mut per_member = vec![0.0; members.len()];
    // Each piece of the edge, and whether it is on a member.
    let mut pieces: Vec<(Seg2, bool)> = Vec::new();
    for (p, on) in plate_layout::boundary_runs(&strips, boundary) {
        if let Some(len) = on.and_then(|i| per_member.get_mut(i)) {
            *len += seg_length(&p);
        }
        pieces.push((p, on.is_some()));
    }
    let run = |segs: Vec<Seg2>, closed: bool| EdgeRun { length: segs.iter().map(seg_length).sum(), segs, closed };
    // Starting at a piece on no member, no run wraps past the end.
    let first_off = pieces.iter().position(|&(_, on)| !on);
    let mut runs = Vec::new();
    let mut cur = Vec::new();
    let rotated = pieces.iter().cycle().skip(first_off.unwrap_or(0));
    for &(p, on) in rotated.take(pieces.len()) {
        if on {
            cur.push(p);
        } else if !cur.is_empty() {
            runs.push(run(std::mem::take(&mut cur), false));
        }
    }
    if !cur.is_empty() {
        runs.push(run(cur, first_off.is_none()));
    }
    Ok(EdgeRuns { runs, per_member })
}

/// Each member's side edges inside the plate, outside the other members, and not on the
/// plate's edge.
///
/// A member's two side edges are taken over `±1.5 (reach + width)` along it for a through
/// member, from its start to `1.5 (reach + width)` for a branch. Each is cut where it crosses
/// the boundary and the other members' side edges and start lines, and a piece is kept when its
/// midpoint is inside the boundary, more than 0.5 mm from it, and outside every other member's
/// region; consecutive kept pieces join into one run. Runs are listed member by member, left side
/// edge first, each ascending along the member.
///
/// `boundary` is a simple loop, as [`outline`] gives; a self-crossing loop is not refused and
/// gives meaningless results, without panicking.
///
/// # Errors
///
/// `InvalidInput` for a member count or member number [`outline`] refuses, more than
/// [`MAX_SEGMENTS`] boundary segments, a segment other than a line or an arc (not supported yet),
/// and a boundary number that is not finite or out of range.
pub fn overhang_runs(members: &[Member], boundary: &Loop2) -> Result<Vec<OverhangRun>> {
    validate(members)?;
    check_boundary(boundary)?;
    let strips: Vec<Strip> = members.iter().map(Member::strip).collect();
    let reaches: Vec<f64> = members.iter().map(|m| m.reach).collect();
    let runs = plate_layout::overhang_pieces(&strips, &reaches, boundary, OVERHANG_CLEAR);
    Ok(runs.into_iter().map(|(member, seg, length)| OverhangRun { seg, length, member }).collect())
}

/// The area of the plate lying on member `i`'s face, without its sign: `boundary` (expected
/// counter-clockwise) clipped by the member's side edges, and a branch's start line
/// ([`plate_layout::strip_contact`]).
///
/// `boundary` is a simple loop, as [`outline`] gives; a self-crossing loop is not refused and
/// gives meaningless results, without panicking.
///
/// # Errors
///
/// `InvalidInput` for a member count or member number [`outline`] refuses, an `i` past the last
/// member, more than [`MAX_SEGMENTS`] boundary segments, a segment other than a line or an arc
/// (not supported yet), and a boundary number that is not finite or out of range.
pub fn contact_area(members: &[Member], i: usize, boundary: &Loop2) -> Result<f64> {
    validate(members)?;
    check_boundary(boundary)?;
    let m = members.get(i).ok_or_else(|| invalid("a member index past the last member"))?;
    Ok(plate_layout::strip_contact(boundary, &m.strip()).signed_area().abs())
}

/// Thinnest gap (mm) under the plate that takes a packer.
pub const MIN_PACKER: f64 = 0.5;

/// The packer under the plate on member `i`: its band inside the plate, less the footprint of
/// every member whose face is nearer the plate (`gaps[q] < gaps[i]`) or as near and earlier in
/// member order (`gaps[q] == gaps[i]` and `q < i`), as disjoint pieces (convex when the plate
/// outline is). Empty when its gap is under [`MIN_PACKER`] or nothing is left. So no two members'
/// packers overlap: where their regions do, the nearer member's, or the earlier one's, takes it.
///
/// `boundary` is clipped by member `i`'s side edges and a branch's start line. Then, for each
/// such member in member order, every piece is replaced by its non-empty clips to the three
/// parts of the plane outside that member: past its left side edge, past its right side edge, and,
/// for a branch, its band behind its start line. Pieces are listed in that order, so there are at
/// most 3^5 = 243 of them.
///
/// `boundary` is a simple loop, as [`outline`] gives; a self-crossing loop is not refused and
/// gives meaningless results, without panicking.
///
/// # Errors
///
/// `InvalidInput` for a member count or member number [`outline`] refuses, an `i` past the last
/// member, a gap count other than the member count, a gap that is negative or not finite, more
/// than [`MAX_SEGMENTS`] boundary segments, a segment other than a line or an arc (not supported
/// yet), and a boundary number that is not finite or out of range.
pub fn packer_region(members: &[Member], i: usize, gaps: &[f64], boundary: &Loop2) -> Result<Vec<Loop2>> {
    validate(members)?;
    check_boundary(boundary)?;
    if gaps.len() != members.len() {
        return Err(invalid("a gap count other than the member count"));
    }
    if !gaps.iter().all(|g| g.is_finite() && *g >= 0.0) {
        return Err(invalid("a gap that is negative or not finite"));
    }
    let (m, &gap) = members.get(i).zip(gaps.get(i)).ok_or_else(|| invalid("a member index past the last member"))?;
    if gap < MIN_PACKER {
        return Ok(Vec::new());
    }
    // (gap, index) in lexicographic order: nearer, or as near and earlier. No gap is NaN.
    let nearer: Vec<Strip> = members.iter().zip(gaps).enumerate().filter(|&(j, (_, &g))| (g, j) < (gap, i)).map(|(_, (q, _))| q.strip()).collect();
    Ok(plate_layout::packer_pieces(boundary, &m.strip(), &nearer))
}

/// A [`packer_region`] piece of `laid`'s member cut back to where its body is along the member
/// (`laid.along`): a member shorter than the reach doesn't get a packer past its end. `None` when
/// nothing is left.
///
/// # Errors
///
/// `InvalidInput` for a piece [`clip_half_plane`] refuses, and a piece that is not one simple loop
/// (a concave plate's packer in two parts, not supported yet): it would not extrude as one solid.
pub fn trim_packer(piece: &Loop2, laid: &Laid) -> Result<Option<Loop2>> {
    let (dir, (lo, hi)) = (laid.member.dir, laid.along);
    let mut piece = clip_half_plane(piece, dir * hi, dir)?;
    // A branch's start is its strip's already; a through member's body ends either way.
    if laid.member.through && !piece.segs.is_empty() {
        piece = clip_half_plane(&piece, dir * lo, -dir)?;
    }
    if piece.segs.is_empty() {
        return Ok(None);
    }
    if solidcraft_kernel::affine::loop_crosses_itself(&piece, SIMPLE) != Some(false) {
        return Err(invalid("not supported yet: a packer in two parts"));
    }
    Ok(Some(piece))
}

/// The hole circles of diameter `d0` at each hole, clockwise, each one full arc from angle 0:
/// for the caller's packer subtraction.
///
/// # Errors
///
/// `InvalidInput` for a `d0` under 1 mm, past 1e6 mm or not finite, and a hole centre coordinate
/// past 1e6 mm or not finite.
pub fn hole_loops(holes: &[Hole], d0: f64) -> Result<Vec<Loop2>> {
    // Written so a NaN refuses too.
    if !(MIN_HOLE..=MAX_COORD).contains(&d0) {
        return Err(invalid("a hole under 1 mm, past 1e6 mm or not finite"));
    }
    if !holes.iter().all(|h| h.at.x.abs() <= MAX_COORD && h.at.y.abs() <= MAX_COORD) {
        return Err(invalid("a hole centre past 1e6 mm or not finite"));
    }
    let centres: Vec<Point2> = holes.iter().map(|h| h.at).collect();
    Ok(circle_loops(&centres, 0.5 * d0))
}

/// Least distance (mm) a hole circle keeps from the plate edge, and from another hole circle,
/// past touching it.
const HOLE_CLEAR: f64 = 1e-6;

/// The plate: `boundary` (counter-clockwise) less the [`hole_loops`] circle of diameter `d0` at
/// each hole. Every circle lies strictly inside the boundary and clear of every other circle, so
/// the region's loops are disjoint; [`holes`] alone doesn't promise that (a pitch of `d0`, a gauge
/// under `d0`, or holes on two members near J can touch).
///
/// `boundary` is a simple loop, as [`outline`] gives; a self-crossing loop is not refused and
/// gives meaningless results, without panicking.
///
/// # Errors
///
/// Those of [`hole_loops`], more than [`MAX_SEGMENTS`] boundary segments, a segment other than a
/// line or an arc (not supported yet), a boundary number that is not finite or out of range, a
/// boundary that doesn't run counter-clockwise, a hole centre outside the boundary, a hole centre
/// no more than `d0 / 2` + 1e-6 mm from it, and two hole centres no more than `d0` + 1e-6 mm
/// apart.
pub fn plate_region(boundary: &Loop2, holes: &[Hole], d0: f64) -> Result<Region2> {
    check_boundary(boundary)?;
    // Written so a NaN area (ends far enough apart to overflow) refuses too.
    if !(boundary.signed_area() > 0.0) {
        return Err(invalid("the plate outline must run counter-clockwise"));
    }
    let loops = hole_loops(holes, d0)?;
    for h in holes {
        if !boundary.contains(h.at) {
            return Err(invalid("a hole centre outside the plate"));
        }
        if boundary.segs.iter().any(|s| seg_distance(s, h.at) <= 0.5 * d0 + HOLE_CLEAR) {
            return Err(invalid("edge distance must be more than half the hole"));
        }
    }
    let centres: Vec<Point2> = holes.iter().map(|h| h.at).collect();
    if any_pair_within(&centres, d0 + HOLE_CLEAR) {
        return Err(invalid("holes that overlap or touch"));
    }
    Ok(Region2 { outer: boundary.clone(), holes: loops })
}

/// Farthest (mm) the members' lines may pass from J, and a branch's end may be from it.
pub const MEET_TOLERANCE: f64 = 0.5;
/// [`joint_frame`]'s refusal of lines that don't all pass near one point: the joint doesn't meet.
pub const NO_MEETING: &str = "not supported yet: members must meet at one point";
/// [`axes`]' refusal of a line that neither runs through J nor ends there: the joint doesn't meet.
pub const NO_REACH: &str = "a member doesn't reach the joint";
/// [`laid`]'s refusal of bounds other than the section's sides.
pub const OFF_SQUARE: &str = "not supported yet: a member turned off square to the plate";
/// Most a member line's unit direction may rise out of the plate's plane.
const FLAT: f64 = 1e-6;
/// Farthest (mm) from the world origin a member line's end, or a body bound, may be.
const MAX_COORD: f64 = 1e6;

/// The plate's frame at a joint: `origin` is J on the picked face's plane, `x`/`y` lie in it, `z`
/// is the face's outward normal.
#[derive(Clone, Debug, PartialEq)]
pub struct JointFrame {
    /// The frame: origin J, the face's x and y axes.
    pub frame: Frame,
}

/// One member at the joint before its body is measured.
#[derive(Clone, Debug, PartialEq)]
pub struct Axes {
    /// Unit direction away from J, in the joint frame's x/y.
    pub dir: Vec2,
    /// Runs past J on both sides (a chord).
    pub through: bool,
    /// World → the member's own frame at J: x along `dir`, y its left normal in the plate plane,
    /// z the plate normal, origin J. Column-major as `transform_matrix` takes it: `m[column][row]`,
    /// the translation in `m[3]`, so `local[r] = m[0][r] x + m[1][r] y + m[2][r] z + m[3][r]`.
    pub to_local: [[f64; 4]; 4],
}

/// A member measured: the layout member plus its faces' heights above the plate plane (local z).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Laid {
    /// The layout member.
    pub member: Member,
    /// Where its body begins and ends along `member.dir` (local x): its packers stop there.
    pub along: (f64, f64),
    /// Height of its body's top above the plate plane.
    pub top: f64,
    /// Height of its body's bottom above the plate plane.
    pub bottom: f64,
}

/// `line` in `frame`'s plane: its two ends and its unit direction there.
fn in_plane(frame: &Frame, (a, b): (Point3, Point3)) -> Result<(Point2, Point2, Vec2)> {
    let ok = |p: Point3| p.to_array().iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD);
    if !(ok(a) && ok(b)) {
        return Err(invalid("a member line not finite or past 1e6 mm"));
    }
    // Finite: both ends and the frame are.
    plate_layout::line_in_plane(&frame.to_plane(), a, b, FLAT).map_err(|e| match e {
        LineInPlane::NoLength => invalid("a member line of no length"),
        LineInPlane::NotParallel => invalid("not supported yet: a member must lie parallel to the plate"),
    })
}

/// J and the plate's frame: J is the mean of the pairwise meets of the members' lines projected
/// into `face`'s plane (parallel pairs skipped), on that plane; the frame keeps `face`'s axes.
///
/// # Errors
///
/// `InvalidInput` for a `face` whose axes are not orthonormal, fewer than 2 or more than
/// [`MAX_MEMBERS`] lines, a line not finite, past 1e6 mm or of no length, a line not parallel to
/// the face's plane (not supported yet), and lines that don't all pass within [`MEET_TOLERANCE`]
/// of J (not supported yet).
pub fn joint_frame(face: &Frame, lines: &[(Point3, Point3)]) -> Result<JointFrame> {
    let plane = face.to_plane();
    if !plane_is_orthonormal(&plane) {
        return Err(invalid("a face frame that is not orthonormal"));
    }
    if !(MIN_MEMBERS..=MAX_MEMBERS).contains(&lines.len()) {
        return Err(invalid("a plate joins 2 to 6 members"));
    }
    let flat = lines.iter().map(|&l| in_plane(face, l)).collect::<Result<Vec<_>>>()?;
    // No meets at all (every pair parallel): a collinear butt joint's shared end, or a refusal.
    let Some(j) = meets_mean(&flat).or_else(|| shared_end(&flat, MEET_TOLERANCE)).filter(|&j| lines_pass_near(&flat, j, MEET_TOLERANCE)) else {
        return Err(invalid(NO_MEETING));
    };
    Ok(JointFrame { frame: Frame { origin: plane_point(&plane, j, 0.0).to_array(), x_axis: face.x_axis, y_axis: face.y_axis } })
}

/// Most member lines in the face's plane [`find_joints`] searches for joints.
pub const MAX_FIND_LINES: usize = 512;

/// Most member lines [`find_joints`] takes, in any plane: only those in the face's plane are
/// searched, so a frame with many more members than one plane holds still lists its joints.
pub const MAX_FIND_INPUT: usize = 8192;

/// The joints in `face`'s plane: each a set of line indices, ascending.
///
/// A line takes part when it is finite and within 1e6 mm, has length, lies parallel to the face
/// and both its ends lie between −[`MEET_TOLERANCE`] and `band` + [`MEET_TOLERANCE`] below the
/// face's plane (along −n, n = x × y); other lines are skipped. The candidate points, in the
/// plane, are every end of a taking-part line and every meet of two non-parallel ones lying on
/// both, or past an end by less than [`MEET_TOLERANCE`]. A candidate's joint is every taking-part
/// line passing within [`MEET_TOLERANCE`] of it; one of 2 to [`MAX_MEMBERS`] lines is kept when
/// [`joint_frame`] and [`axes`] take its lines, as a plate's evaluation does. Joints are
/// deduplicated by their index set, each at its candidate point nearest `near` projected into the
/// plane, and sorted by that distance, ties by the index set.
///
/// # Errors
///
/// `InvalidInput` for a `face` whose axes are not orthonormal, more than [`MAX_FIND_INPUT`]
/// lines, more than [`MAX_FIND_LINES`] of them taking part, a `band` not finite or not in
/// (0, 1e6] mm, and a `near` not finite or past 1e6 mm.
pub fn find_joints(face: &Frame, lines: &[(Point3, Point3)], band: f64, near: Point3) -> Result<Vec<Vec<usize>>> {
    let plane = face.to_plane();
    if !plane_is_orthonormal(&plane) {
        return Err(invalid("a face frame that is not orthonormal"));
    }
    if lines.len() > MAX_FIND_INPUT {
        return Err(invalid("more than 8192 lines to search for joints"));
    }
    if !(band.is_finite() && band > 0.0 && band <= MAX_COORD) {
        return Err(invalid("a band not finite or not in (0, 1e6] mm"));
    }
    if !near.to_array().iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD) {
        return Err(invalid("a near point not finite or past 1e6 mm"));
    }
    // A NaN depth is outside the range, so a line not finite is skipped here or by `in_plane`.
    let deep_enough = |p: Point3| (-MEET_TOLERANCE..=band + MEET_TOLERANCE).contains(&-plane.height(p));
    let flat: Vec<(usize, Point2, Point2, Vec2)> = lines
        .iter()
        .enumerate()
        .filter(|&(_, &(a, b))| deep_enough(a) && deep_enough(b))
        .filter_map(|(i, &l)| in_plane(face, l).ok().map(|(a, b, u)| (i, a, b, u)))
        .collect();
    if flat.len() > MAX_FIND_LINES {
        return Err(invalid("more than 512 lines in the face's plane to search for joints"));
    }
    let ends: Vec<(Point2, Point2)> = flat.iter().map(|&(_, a, b, _)| (a, b)).collect();
    let mut candidates: Vec<Point2> = ends.iter().flat_map(|&(a, b)| [a, b]).collect();
    candidates.extend(line_meets_inside(&flat.iter().map(|&(_, a, b, u)| (a, b, u)).collect::<Vec<_>>(), MEET_TOLERANCE));
    let distances = distances_to(&candidates, plane.to_local(near));
    // ponytail: O(n³) scan over every candidate and line, fine up to MAX_FIND_LINES (512); bucket
    // the lines on a grid like SolidCraft's `frame_corners::meetings` if trusses grow past that.
    // Each set at its candidate point nearest `near`.
    let mut nearest: std::collections::BTreeMap<Vec<usize>, f64> = std::collections::BTreeMap::new();
    for (&x, &d) in candidates.iter().zip(&distances) {
        let set: Vec<usize> = lines_near(&ends, x, MEET_TOLERANCE).into_iter().filter_map(|k| flat.get(k).map(|&(i, ..)| i)).collect();
        if (MIN_MEMBERS..=MAX_MEMBERS).contains(&set.len()) {
            let at = nearest.entry(set).or_insert(d);
            *at = at.min(d);
        }
    }
    // Only the sets a plate can be laid on, as evaluation finds them: lines meeting at one point
    // that each runs through or ends at.
    let takes = |set: &[usize]| {
        let ls: Vec<(Point3, Point3)> = set.iter().filter_map(|&i| lines.get(i).copied()).collect();
        joint_frame(face, &ls).is_ok_and(|j| ls.iter().all(|&l| axes(&j, l).is_ok()))
    };
    let mut joints: Vec<(f64, Vec<usize>)> = nearest.into_iter().filter(|(s, _)| takes(s)).map(|(s, d)| (d, s)).collect();
    joints.sort_by(|(d, s), (e, t)| d.total_cmp(e).then_with(|| s.cmp(t)));
    Ok(joints.into_iter().map(|(_, s)| s).collect())
}

/// `line`'s axes at J: through when J lies within [`MEET_TOLERANCE`] of the line and inside it by
/// more than that from both ends (`dir` from its first end to its second), a branch when one end
/// is within [`MEET_TOLERANCE`] of J (`dir` away from J).
///
/// # Errors
///
/// `InvalidInput` for a joint frame whose axes are not orthonormal, a line not finite, past 1e6 mm
/// or of no length, a line not parallel to the plate (not supported yet), and a line that neither
/// passes through J nor ends at it.
pub fn axes(joint: &JointFrame, line: (Point3, Point3)) -> Result<Axes> {
    let frame = &joint.frame;
    let plane = frame.to_plane();
    if !plane_is_orthonormal(&plane) {
        return Err(invalid("a joint frame that is not orthonormal"));
    }
    let (a, b, u) = in_plane(frame, line)?;
    let (dir, through) = line_at_origin(a, b, u, MEET_TOLERANCE).ok_or_else(|| invalid(NO_REACH))?;
    Ok(Axes { dir, through, to_local: member_frame(&plane, dir) })
}

/// How far (relative) a body's y and z spans may differ from its section's sides and still be
/// square to the plate.
const SQUARE: f64 = 1e-6;

/// The layout member from its body's exact bounds `lo`, `hi` in its [`Axes::to_local`] frame:
/// `side` the middle of y, `width` its span, `flat` the width less two `outer_radius`, `start`
/// `lo.x` for a branch (0 for a through member), `ends` the span of x, and `top`, `bottom` the
/// bounds' z. `section` is the tube's stored width and height: the y and z spans must be those sides, in either order,
/// to within 1e-6 of their size, or the tube is turned about its axis and its bounds aren't it.
///
/// # Errors
///
/// `InvalidInput` for a number not finite or past 1e6 mm, a section side not positive, bounds
/// with a low end past the high end or no width, spans other than the section's sides (a member
/// turned off square to the plate, not supported yet), and an `outer_radius` negative or over
/// half the width.
pub fn laid(axes: &Axes, lo: Point3, hi: Point3, section: [f64; 2], outer_radius: f64, reach: f64) -> Result<Laid> {
    let [w, h] = section;
    let numbers = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z, w, h, outer_radius, reach];
    if !numbers.iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD) {
        return Err(invalid("a body bound, section, radius or reach not finite or past 1e6 mm"));
    }
    if !(w > 0.0 && h > 0.0) {
        return Err(invalid("a section side not positive"));
    }
    if !(lo.x <= hi.x && lo.y < hi.y && lo.z <= hi.z) {
        return Err(invalid("body bounds with a low end past the high end"));
    }
    let bounds = Aabb3 { min: lo, max: hi };
    let (size, middle) = (bounds.size(), bounds.center());
    let (width, depth) = (size.y, size.z);
    let same = |a: f64, b: f64| (a - b).abs() <= SQUARE * a.max(b);
    if !(same(width, w) && same(depth, h) || same(width, h) && same(depth, w)) {
        return Err(invalid(OFF_SQUARE));
    }
    let flat = width - 2.0 * outer_radius;
    if outer_radius < 0.0 || flat < 0.0 {
        return Err(invalid("an outer corner radius negative or over half the member width"));
    }
    Ok(Laid {
        member: Member {
            dir: axes.dir,
            side: middle.y,
            width,
            flat,
            through: axes.through,
            start: if axes.through { 0.0 } else { lo.x },
            reach,
            ends: Some((lo.x, hi.x)),
        },
        along: (lo.x, hi.x),
        top: hi.z,
        bottom: lo.z,
    })
}

/// `frame` moved `by` along its normal (`x × y`), its axes kept: the plane a plate or a packer
/// sits on at that height.
///
/// # Errors
///
/// `InvalidInput` for a frame whose axes are not orthonormal and a `by` not finite or past 1e6 mm.
pub fn lifted(frame: &Frame, by: f64) -> Result<Frame> {
    let plane = frame.to_plane();
    if !plane_is_orthonormal(&plane) {
        return Err(invalid("a frame that is not orthonormal"));
    }
    if !(by.is_finite() && by.abs() <= MAX_COORD) {
        return Err(invalid("a height not finite or past 1e6 mm"));
    }
    Ok(Frame::from_plane(&plate_layout::lifted(&plane, by)))
}

/// Where a joint's plates sit and how far each member's faces stop short of them, in the joint
/// frame's z.
#[derive(Clone, Debug, PartialEq)]
pub struct Levels {
    /// The highest top: the near plate's plane and the near packers' end.
    pub top: f64,
    /// The lowest bottom: the far plate's plane and the far packers' start.
    pub bottom: f64,
    /// The near plate's extrusion range from its plane: 0 to the thickness.
    pub near_plate: (f64, f64),
    /// The far plate's extrusion range from its plane: minus the thickness to 0.
    pub far_plate: (f64, f64),
    /// Each member's gap under the near plate: `top` less its top.
    pub near_gaps: Vec<f64>,
    /// Each member's gap over the far plate: its bottom less `bottom`.
    pub far_gaps: Vec<f64>,
}

/// The plates' levels over the members `laid` for a plate `thickness` thick.
///
/// # Errors
///
/// `InvalidInput` for fewer than 2 or more than [`MAX_MEMBERS`] members, a top or bottom not finite
/// or past 1e6 mm, and a thickness not positive, finite and within 1e6 mm.
pub fn levels(laid: &[Laid], thickness: f64) -> Result<Levels> {
    if !(MIN_MEMBERS..=MAX_MEMBERS).contains(&laid.len()) {
        return Err(invalid("a plate joins 2 to 6 members"));
    }
    if !laid.iter().all(|l| [l.top, l.bottom].iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD)) {
        return Err(invalid("a member top or bottom not finite or past 1e6 mm"));
    }
    if !(thickness.is_finite() && thickness > 0.0 && thickness <= MAX_COORD) {
        return Err(invalid("a plate thickness not positive, finite and within 1e6 mm"));
    }
    let top = laid.iter().map(|l| l.top).fold(f64::NEG_INFINITY, f64::max);
    let bottom = laid.iter().map(|l| l.bottom).fold(f64::INFINITY, f64::min);
    Ok(Levels {
        top,
        bottom,
        near_plate: (0.0, thickness),
        far_plate: (-thickness, 0.0),
        near_gaps: laid.iter().map(|l| top - l.top).collect(),
        far_gaps: laid.iter().map(|l| l.bottom - bottom).collect(),
    })
}

/// Gaps (mm) this small are none: the faces are flush.
const FLUSH: f64 = 1e-6;

/// The gaps too thin for a packer, as (member index, gap): over 1e-6 mm (flush) and under
/// [`MIN_PACKER`], in member order. For [`Levels::near_gaps`] or [`Levels::far_gaps`].
pub fn thin_gaps(gaps: &[f64]) -> Vec<(usize, f64)> {
    gaps.iter().copied().enumerate().filter(|&(_, g)| FLUSH < g && g < MIN_PACKER).collect()
}

/// One hole's axis and the depth ranges it passes, each measured along `dir` from `origin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoleCut {
    /// The member it's on.
    pub member: usize,
    /// The hole centre on the near plate's outer face.
    pub origin: Point3,
    /// The plate normal into the members: the joint frame's −z.
    pub dir: Vec3,
    /// The near plate: 0 to its thickness.
    pub plate: (f64, f64),
    /// The far plate, with both sides plated.
    pub far_plate: Option<(f64, f64)>,
    /// The member's near wall: from its top face down by its wall (under any packer).
    pub near_wall: (f64, f64),
    /// The member's far wall: from its bottom face up by its wall.
    pub far_wall: (f64, f64),
    /// The pilot hole from the near wall's start, as deep as the pilot depth.
    pub pilot: Option<(f64, f64)>,
    /// The pilot hole from the far wall's end, as deep, with both sides plated.
    pub far_pilot: Option<(f64, f64)>,
}

/// Each of `holes`' axis and depths in the joint `frame`: the near plate sits on the highest top
/// of `laid`, `thickness` thick, and the far plate, when `both`, under the lowest bottom; member
/// `i`'s wall is `walls[i]`, a tube's wall or a solid section's whole depth: a wall of the depth or
/// more (or within 1e-6 under it) is taken as the depth, so a solid section may pass its larger
/// side whichever way up it lies. With a `pilot` depth each hole gets its pilot from the near
/// wall's start, and with `both` one from the far wall's end too.
///
/// # Errors
///
/// `InvalidInput` for a frame whose axes are not orthonormal, [`levels`]' refusals, a wall count
/// other than the member count, a wall not positive, finite and within half its member's depth
/// or at least all of it, a pilot depth not finite, not positive or not less than a member's
/// depth, with `both` two pilots that would meet (a pilot depth of half a member's depth or more),
/// a hole on no member, and a hole centre not finite or past 1e6 mm.
pub fn hole_cuts(
    frame: &Frame,
    laid: &[Laid],
    walls: &[f64],
    holes: &[Hole],
    thickness: f64,
    both: bool,
    pilot: Option<f64>,
) -> Result<Vec<HoleCut>> {
    let plane = frame.to_plane();
    if !plane_is_orthonormal(&plane) {
        return Err(invalid("a frame that is not orthonormal"));
    }
    let lv = levels(laid, thickness)?;
    if walls.len() != laid.len() {
        return Err(invalid("one wall per member"));
    }
    // A solid section's wall is its whole depth: from `laid`'s 1e-6 under it up, the depth itself.
    let solid = |w: f64, depth: f64| w >= depth - SQUARE * w.max(depth);
    let walls: Vec<f64> = laid
        .iter()
        .zip(walls)
        .map(|(l, &w)| {
            let depth = l.top - l.bottom;
            let positive = w.is_finite() && w > 0.0;
            if positive && 2.0 * w <= depth {
                Ok(w)
            } else if positive && solid(w, depth) {
                Ok(depth)
            } else {
                Err(invalid("a wall not positive, finite and within half its member's depth or all of it"))
            }
        })
        .collect::<Result<_>>()?;
    if let Some(p) = pilot {
        let depths = || laid.iter().map(|l| l.top - l.bottom);
        if !(p.is_finite() && p > 0.0 && depths().all(|d| p < d)) {
            return Err(invalid("a pilot depth not finite, not positive or not less than a member's depth"));
        }
        if both && !depths().all(|d| 2.0 * p < d) {
            return Err(invalid("pilots from both sides that would meet: a pilot depth of half a member's depth or more"));
        }
    }
    let n = plane.normal();
    // The near plate's outer face, in the frame's z, and the far plate's inner face below it.
    let face = lv.top + thickness;
    let far = face - lv.bottom;
    holes
        .iter()
        .map(|h| {
            let (l, &wall) = laid.get(h.member).zip(walls.get(h.member)).ok_or_else(|| invalid("a hole on no member"))?;
            if !(h.at.x.is_finite() && h.at.y.is_finite() && h.at.x.abs() <= MAX_COORD && h.at.y.abs() <= MAX_COORD) {
                return Err(invalid("a hole centre not finite or past 1e6 mm"));
            }
            let (top, bottom) = (face - l.top, face - l.bottom);
            Ok(HoleCut {
                member: h.member,
                origin: plane_point(&plane, h.at, face),
                dir: -n,
                plate: lv.near_plate,
                far_plate: both.then_some((far, far + thickness)),
                near_wall: (top, top + wall),
                far_wall: (bottom - wall, bottom),
                pilot: pilot.map(|p| (top, top + p)),
                far_pilot: pilot.filter(|_| both).map(|p| (bottom - p, bottom)),
            })
        })
        .collect()
}

/// A point on the bore of radius `radius` drilled along unit `dir` from `origin`, half way
/// through `depth` (a range along `dir`, such as a [`HoleCut`]'s wall): where a tapped wall's
/// cylindrical face is found.
///
/// # Errors
///
/// `InvalidInput` for an origin or depth not finite or past 1e6 mm, a direction not of unit
/// length, or a radius not positive and within 1e6 mm.
pub fn bore_point(origin: Point3, dir: Vec3, radius: f64, depth: (f64, f64)) -> Result<Point3> {
    let within = |x: f64| x.is_finite() && x.abs() <= MAX_COORD;
    if ![origin.x, origin.y, origin.z, depth.0, depth.1].into_iter().all(within) {
        return Err(invalid("a bore origin or depth not finite or past 1e6 mm"));
    }
    if !(radius > 0.0 && radius <= MAX_COORD) {
        return Err(invalid("a bore radius not positive and within 1e6 mm"));
    }
    // NaN fails it too.
    let unit = (dir.length() - 1.0).abs() <= 1e-9;
    if !unit {
        return Err(invalid("a bore direction not of unit length"));
    }
    plate_layout::bore_point(origin, dir, radius, depth).ok_or_else(|| invalid("a bore direction not of unit length"))
}

/// The distance between neighbouring holes of two staggered lines `gauge` apart, whose holes
/// sit `pitch` apart along each line with the second line's half a pitch along.
pub fn stagger_pair(gauge: f64, pitch: f64) -> f64 {
    det::hypot(gauge, pitch / 2.0)
}

/// The gauge of two staggered lines whose neighbouring holes, `pitch` apart along each line with
/// the second line's half a pitch along, are `pair` apart: the inverse of [`stagger_pair`], 0
/// when half a pitch already reaches `pair`.
pub fn stagger_gauge(pair: f64, pitch: f64) -> f64 {
    (pair * pair - (pitch / 2.0) * (pitch / 2.0)).max(0.0).sqrt()
}

/// Steepest bevel (radians, 70°) from the plate's normal, taken within 1e-12 rad so that every
/// rounding of 70° in radians passes.
const MAX_BEVEL_ANGLE: f64 = 70.0 * (PI / 180.0) + 1e-12;
/// Under this, 1 plus the cosine of a run's turn at a corner is a turn straight back (within
/// about 0.1° of it).
const HAIRPIN: f64 = 1e-6;
/// Most points [`run_points`] gives for one run.
pub const MAX_RUN_POINTS: usize = 10_000;

/// The face of the plate a bevel opens onto, named from [`bevel_tools`]' frame. Which of them is
/// away from the members is the caller's call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BevelFace {
    /// The face at the frame's plane.
    Outer,
    /// The face lying the thickness under the frame's plane.
    Inner,
}

/// A bevel along the plate's edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BevelSpec {
    /// The plate's thickness.
    pub thickness: f64,
    /// The land: the height of edge left square, at the face the bevel doesn't open onto.
    pub land: f64,
    /// The bevel's angle (radians) from the plate's normal.
    pub angle: f64,
    /// The face the bevel opens onto.
    pub face: BevelFace,
}

/// A closed solid that, cut from the plate, bevels its edge along one piece of a run.
#[derive(Clone, Debug, PartialEq)]
pub enum BevelTool {
    /// Along a line: the loft between two triangles in vertical planes, each plane's x level and
    /// its y the plate's normal, the triangles' vertices in corresponding order.
    Loft {
        /// The two end sections: a plane and a closed triangle, counter-clockwise, in it.
        ends: [(Frame, Loop2); 2],
    },
    /// Along an arc: a triangle revolved about the plate's normal through the arc's centre.
    Revolve {
        /// The profile's plane: origin the arc's centre on the frame's plane, x the radial
        /// direction at one end of the tool, y the plate's normal.
        frame: Frame,
        /// The triangle, counter-clockwise, off the axis.
        profile: Loop2,
        /// The axis in `frame`'s coordinates: a point on it and its direction.
        axis: (Point2, Vec2),
        /// How far (radians, positive, at most a turn) the profile turns, toward `frame`'s normal
        /// (`x × y`).
        angle: f64,
    },
}

/// The tools that, cut from the plate, bevel its edge along `runs` (each a string of contiguous
/// pieces of `boundary`, in its order, as [`edge_runs`] gives them), the plate lying from
/// `frame`'s plane down to `spec.thickness` under it. Which of its faces is away from the members
/// is the caller's call: [`BevelFace`] names them from `frame`.
///
/// One tool for each piece, after joining pieces that carry straight on (a line along the same
/// line, an arc round the same circle). Its cross-section is the triangle with vertices on the
/// edge at the land, on the edge at the bevelled face, and `(thickness - land) tan(angle)` in from
/// the edge on that face. A line's tool is a [`BevelTool::Loft`], an arc's a
/// [`BevelTool::Revolve`]. A run's own ends are square to its piece (radial on an arc), and a
/// closed run has none. Between two lines the tools meet in a mitre. Where a convex corner's mitre
/// would leave a tool's inner edge under half its piece, that tool ends square at the corner
/// instead, which cuts the same there (the two bevels overlap). Where a reflex corner's mitre would
/// reach past the corner further than either piece is long, both end square, keeping a small notch
/// of square edge. At any corner touching an arc both tools end square (radially, on the arc):
/// exact at a convex or tangent corner, a small notch at a reflex one.
///
/// `boundary` is a simple loop, as [`outline`] gives; a self-crossing loop is not refused and
/// gives meaningless results, without panicking.
///
/// # Errors
///
/// `InvalidInput` for a frame whose axes are not orthonormal, a thickness not positive, finite and
/// within 1e6 mm, a land not in `[0, thickness)`, an angle not in `(0°, 70°]`, a boundary
/// [`edge_runs`] refuses or that bounds no area, more than [`MAX_SEGMENTS`] run pieces, a run piece
/// not a finite line or arc of some length, a run that turns straight back on itself, and an arc
/// with the plate toward its centre no wider than the bevel.
pub fn bevel_tools(frame: &Frame, boundary: &Loop2, runs: &[EdgeRun], spec: &BevelSpec) -> Result<Vec<BevelTool>> {
    if !plane_is_orthonormal(&frame.to_plane()) {
        return Err(invalid("a frame that is not orthonormal"));
    }
    let BevelSpec { thickness, land, angle, face } = *spec;
    // Written so a NaN refuses too.
    if !(thickness > 0.0 && thickness <= MAX_COORD) {
        return Err(invalid("a plate thickness not positive, finite and within 1e6 mm"));
    }
    if !(land >= 0.0 && land < thickness) {
        return Err(invalid("a land not in [0, thickness)"));
    }
    if !(angle > 0.0 && angle <= MAX_BEVEL_ANGLE) {
        return Err(invalid("a bevel angle not in (0°, 70°]"));
    }
    check_boundary(boundary)?;
    let area = boundary.signed_area();
    let inward = if area > EPS * EPS {
        1.0
    } else if area < -(EPS * EPS) {
        -1.0
    } else {
        return Err(invalid("a boundary that bounds no area"));
    };
    if runs.iter().map(|r| r.segs.len()).sum::<usize>() > MAX_SEGMENTS {
        return Err(invalid("runs of too many pieces"));
    }
    if !runs.iter().flat_map(|r| &r.segs).all(|s| seg_ok(s) && seg_length(s) > EPS) {
        return Err(invalid("a run piece not a finite line or arc of some length"));
    }
    let depth = thickness - land;
    let (land_z, face_z) = match face {
        BevelFace::Outer => (-depth, 0.0),
        BevelFace::Inner => (-land, -thickness),
    };
    let width = depth * det::tan(angle);
    let plane = frame.to_plane();
    let join = |a: &Seg2, b: &Seg2| {
        plate_layout::bevel_join(a, b, inward, width, HAIRPIN).ok_or_else(|| invalid("a run that turns straight back on itself"))
    };
    let mut tools = Vec::new();
    for run in runs {
        let pieces = plate_layout::joined_pieces(&run.segs);
        // A closed run's first piece follows its last.
        let before = run.closed.then(|| pieces.last()).flatten();
        let after = run.closed.then(|| pieces.first()).flatten();
        let prevs = std::iter::once(before).chain(pieces.iter().map(Some));
        let nexts = pieces.iter().skip(1).map(Some).chain(std::iter::once(after));
        for ((seg, prev), next) in pieces.iter().zip(prevs).zip(nexts) {
            let start = prev.map_or(Ok(BevelJoin::Square), |p| join(p, seg))?;
            let end = next.map_or(Ok(BevelJoin::Square), |q| join(seg, q))?;
            tools.push(match *seg {
                Seg2::Arc { center, radius, start: from, sweep } => {
                    let s = plate_layout::arc_tool_section(&plane, center, radius, from, sweep, land_z, face_z, width, inward)
                        .ok_or_else(|| invalid("an arc no wider than its bevel"))?;
                    BevelTool::Revolve {
                        frame: Frame::from_plane(&s.plane),
                        profile: s.profile,
                        axis: (Point2::new(0.0, 0.0), Vec2::new(0.0, 1.0)),
                        angle: sweep.abs(),
                    }
                }
                _ => {
                    let ends = plate_layout::line_tool_sections(&plane, seg.start(), seg.end(), start, end, land_z, face_z, width, inward)
                        .ok_or_else(|| invalid("a run piece not a finite line or arc of some length"))?;
                    BevelTool::Loft { ends: ends.map(|e| (Frame::from_plane(&e.plane), e.profile)) }
                }
            });
        }
    }
    Ok(tools)
}

/// The pieces `segs` (each starting where the one before ends) lifted `height` along `frame`'s
/// normal, as one string of points: each line's ends, and along each arc enough points that no
/// chord strays more than [`ARC_TOLERANCE`] from it, its ends exact.
///
/// # Errors
///
/// `InvalidInput` for a frame whose axes are not orthonormal, a height not finite or past 1e6 mm,
/// more than [`MAX_SEGMENTS`] pieces, a piece not a finite line or arc, and more than
/// [`MAX_RUN_POINTS`] points.
pub fn run_points(frame: &Frame, segs: &[Seg2], height: f64) -> Result<Vec<Point3>> {
    let plane = lifted(frame, height)?.to_plane();
    if segs.len() > MAX_SEGMENTS {
        return Err(invalid("a run of too many pieces"));
    }
    if !segs.iter().all(seg_ok) {
        return Err(invalid("a run piece not a finite line or arc"));
    }
    plate_layout::seg_points(&plane, segs, ARC_TOLERANCE, MAX_RUN_POINTS).ok_or_else(|| invalid("a run of more than 10,000 points"))
}

/// One point inside each of `boundary`'s pieces, its middle, lifted `height` along `frame`'s
/// normal: where that edge of a plate face is picked.
///
/// `boundary` is a simple loop, as [`outline`] gives; a self-crossing loop is not refused and
/// gives meaningless results, without panicking.
///
/// # Errors
///
/// `InvalidInput` for a frame whose axes are not orthonormal, a height not finite or past 1e6 mm,
/// and a boundary [`edge_runs`] refuses.
pub fn edge_points(frame: &Frame, boundary: &Loop2, height: f64) -> Result<Vec<Point3>> {
    let plane = lifted(frame, height)?.to_plane();
    check_boundary(boundary)?;
    Ok(plate_layout::seg_midpoints(&plane, &boundary.segs))
}

#[cfg(test)]
#[path = "joint_plate_tests.rs"]
mod tests;
