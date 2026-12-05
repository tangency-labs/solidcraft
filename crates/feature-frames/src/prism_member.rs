//! Straight members: a planar section run along a line from the line's start, each end square at
//! the line's end or cut in a plane. Where a member's middle line is and where its ends cross it,
//! the plane an end moves to when the member is trimmed or extended to a plane or butted against
//! a side of another member, and the range its section is extruded over before slanted ends are
//! cut.
//!
//! Not upstream: SolidCraft's frame-member trim geometry (its document's `eval_frame.rs`), moved
//! into the kernel so the layers above compute no geometry (docs/layers.md §1). The trim workflow
//! that sequences these is `solidcore-ops`' (`frame_trim`).
//!
//! | Rust              | What it answers                                                  |
//! |-------------------|------------------------------------------------------------------|
//! | [`Member::along`] | a member from its section's frame, its line and its section box  |
//! | [`axis`]          | the middle line, and where each end crosses it                   |
//! | [`extent`]        | the extrusion range, and which ends are cut at a slant           |
//! | [`to_plane`]      | the end that moves to a plane, and where it is cut               |
//! | [`butt`]          | the end that butts against a side of another member, and its cut |
//! | [`Cut`]           | an end's cut: a point on its plane and its unit normal           |
//!
//! Deviations: none (no upstream counterpart). No recursion.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests, kept as written

use cad_values::{Plane, Vec2, Vec3};
use solidcraft_math::prelude::*;

/// A member laid out: its section's frame at the line's start (the profile's own origin at the
/// frame's origin, `x × y` along the line), the line's unit direction and length, and the
/// section's bounding box in the frame's coordinates. The record's
/// ([`crate::frame_data::MemberData`]), made and checked here.
pub use crate::frame_data::MemberData as Member;
pub use crate::frame_data::{Axis, Cut, End, Extent, Side};
pub use crate::frames_api::{MemberRefusal as Refusal, RunOn};

/// A squared length below this is no length: the kernel's.
const ZERO_SQ: f64 = 1.0e-24;
/// The square root of [`ZERO_SQ`].
const ZERO: f64 = 1.0e-12;

/// How far along `dir` from `p` the line crosses the plane through `o` with normal `n`: `None`
/// for a direction or normal without length, or a line along the plane.
fn line_plane_intersect(p: Vec3, dir: Vec3, o: Vec3, n: Vec3) -> Option<f64> {
    if !(dir.len2() >= ZERO_SQ && n.len2() >= ZERO_SQ) {
        return None;
    }
    let plane_d = -n.dot(o);
    let largest = if dir.x.abs() > dir.y.abs() { dir.x.abs() } else { dir.y.abs() };
    let largest = if dir.z.abs() > largest { dir.z.abs() } else { largest };
    let tol = ZERO * largest + ZERO_SQ;
    let denom = dir.dot(n);
    if denom.abs() < tol {
        return None;
    }
    Some(-(plane_d + p.dot(n)) / denom)
}

/// Where the lines `p1 + t1 d1` and `p2 + t2 d2` come closest, as `(t1, t2)`: `None` for a
/// direction without length or lines that run alongside each other.
fn line_line_closest_point(p1: Vec3, d1: Vec3, p2: Vec3, d2: Vec3) -> Option<(f64, f64)> {
    if d1.len2() < ZERO_SQ || d2.len2() < ZERO_SQ {
        return None;
    }
    let cross = d1.cross(d2);
    if cross.len2() < ZERO_SQ {
        return None;
    }
    // The direction of the shortest line between them, and each line's plane holding it.
    let cross = cross.unitized()?;
    let plane1 = cross.cross(d1).unitized()?;
    let plane2 = cross.cross(d2).unitized()?;
    let t1 = line_plane_intersect(p1, d1, p2, plane2)?;
    let t2 = line_plane_intersect(p2, d2, p1, plane1)?;
    Some((t1, t2))
}

/// The point `(p, level)` of `plane` in the world: `origin + p.x x + p.y y + level n`.
fn to_world(plane: &Plane, p: Vec2, level: f64) -> Vec3 {
    plane.to_world(p) + plane.normal() * level
}

/// A plane meets a member when its normal leans at least this far (the cosine) from square to the
/// member's line: a plane closer to running along the member does not cut it.
pub const MIN_CROSSING: f64 = 1e-6;
/// Farthest (mm) an end may move from its line's start.
pub const MAX_REACH: f64 = 1e6;
/// Shortest (mm) a member may be along any line through its section.
pub const MIN_LENGTH: f64 = 1e-6;

/// How far a member's frame axes and direction may be from unit length, and its axes from
/// square: a frame made by normalising (a sketch plane, a turned section) is unit and square to a
/// few rounding units, far inside this.
pub const FRAME_TOLERANCE: f64 = 1e-9;

/// Two lines are alongside each other, for a butt joint, when the squared sine of the angle
/// between them is at most this.
const ALONGSIDE: f64 = 1e-12;

impl Member {
    /// The member along the line from `start` to `end`, its section in `frame` with the box
    /// `lo`..`hi`.
    ///
    /// # Errors
    /// [`Refusal::Degenerate`] when the line has no length, the box is empty, a number is not
    /// finite or the frame's axes are not unit and square to each other (to [`FRAME_TOLERANCE`]).
    pub fn along(frame: Plane, start: Vec3, end: Vec3, lo: Vec2, hi: Vec2) -> Result<Self, Refusal> {
        let length = start.distance(end);
        let dir = (end - start).unitized().ok_or(Refusal::Degenerate)?;
        Self::checked(frame, dir, length, lo, hi)
    }

    /// A member from its fields as given (an application's copy of a member's data), checked as
    /// [`Member::along`] checks its own: every number finite, the frame's axes unit and square to
    /// each other and `dir` a unit vector (each to [`FRAME_TOLERANCE`]), `length` above zero and
    /// the box not empty. The fields are kept exactly as given, so every member's own fields make
    /// that member again.
    ///
    /// # Errors
    /// [`Refusal::Degenerate`] when a number is not finite, an axis or `dir` is not a unit vector,
    /// the axes are not square, the length is not above zero or the box is empty.
    pub fn from_parts(frame: Plane, dir: Vec3, length: f64, lo: Vec2, hi: Vec2) -> Result<Self, Refusal> {
        Self::checked(frame, dir, length, lo, hi)
    }

    /// The member of these fields, when they are sound: the checks [`Member::along`] and
    /// [`Member::from_parts`] share.
    fn checked(frame: Plane, dir: Vec3, length: f64, lo: Vec2, hi: Vec2) -> Result<Self, Refusal> {
        let finite =
            [frame.origin, frame.x, frame.y].iter().flat_map(|v| [v.x, v.y, v.z]).chain([length, lo.x, lo.y, hi.x, hi.y]).all(f64::is_finite);
        let (x, y) = (frame.x, frame.y);
        // NaN compares false, so a non-finite vector is refused here.
        let unit = |v: Vec3| (v.length() - 1.0).abs() <= FRAME_TOLERANCE;
        let square = x.dot(y).abs() <= FRAME_TOLERANCE;
        if !(finite && unit(x) && unit(y) && square && unit(dir) && length > 0.0 && lo.x <= hi.x && lo.y <= hi.y) {
            return Err(Refusal::Degenerate);
        }
        Ok(Self { frame, dir, length, lo, hi })
    }

    /// The middle of the section box.
    fn middle(&self) -> Vec2 {
        Vec2::new((self.lo.x + self.hi.x) * 0.5, (self.lo.y + self.hi.y) * 0.5)
    }

    /// The section box's corners at the line's start, in one order for both ends.
    fn corners(&self) -> [Vec3; 4] {
        let (lo, hi) = (self.lo, self.hi);
        [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)].map(|c| to_world(&self.frame, c, 0.0))
    }
}

/// How far along `dir` from `p` the line crosses `plane`.
fn crossing(dir: Vec3, p: Vec3, plane: &Plane) -> Result<f64, Refusal> {
    crossing_at(dir, p, plane.origin, plane.normal())
}

/// [`crossing`] of the plane through `o` with normal `n`.
fn crossing_at(dir: Vec3, p: Vec3, o: Vec3, n: Vec3) -> Result<f64, Refusal> {
    if !(n.dot(dir).abs() >= MIN_CROSSING) {
        return Err(Refusal::RunsAlong);
    }
    line_plane_intersect(p, dir, o, n).ok_or(Refusal::RunsAlong)
}

/// The middle line of `m` and where its `ends` (start, end: a plane each, or square at the line's
/// end) cross it.
///
/// # Errors
/// [`Refusal::RunsAlong`] when an end's plane runs along the member.
pub fn axis(m: &Member, ends: &[Option<Plane>; 2]) -> Result<Axis, Refusal> {
    let centre = to_world(&m.frame, m.middle(), 0.0);
    let at = |end: &Option<Plane>, default: f64| match end {
        None => Ok(default),
        Some(plane) => crossing(m.dir, centre, plane),
    };
    let [start, end] = ends;
    let (t0, t1) = (at(start, 0.0)?, at(end, m.length)?);
    Ok(Axis { centre, t0, t1, length: t1 - t0 })
}

/// The range `m`'s section is extruded over for its `ends` (normals out of the member), and which
/// ends are cut at a slant. The ends must leave the whole section between them: their separation
/// is affine over the section, so the box's corresponding corners decide it, even where two
/// slanted ends overlap along the line.
///
/// # Errors
/// [`Refusal::WrongWay`], [`Refusal::TooFar`] or [`Refusal::EndsCross`].
pub fn extent(m: &Member, ends: &[Option<Plane>; 2]) -> Result<Extent, Refusal> {
    let corners = m.corners();
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    // How far along the line an end plane is at each corner.
    let reach = |end: &Option<Plane>, default: f64, start: bool| -> Result<[f64; 4], Refusal> {
        let Some(plane) = end else {
            return Ok([default; 4]);
        };
        let (o, n) = (plane.origin, plane.normal());
        let nd = n.dot(m.dir);
        if !(finite(n) && finite(o) && nd.abs() >= MIN_CROSSING) || (nd < 0.0) != start {
            return Err(Refusal::WrongWay);
        }
        let mut out = [default; 4];
        for (t, c) in out.iter_mut().zip(corners) {
            *t = line_plane_intersect(c, m.dir, o, n).ok_or(Refusal::WrongWay)?;
        }
        Ok(out)
    };
    let [start, end] = ends;
    let s = reach(start, 0.0, true)?;
    let e = reach(end, m.length, false)?;
    if !s.iter().chain(&e).all(|t| t.is_finite() && t.abs() <= MAX_REACH) {
        return Err(Refusal::TooFar);
    }
    if !s.iter().zip(&e).all(|(a, b)| b - a > MIN_LENGTH) {
        return Err(Refusal::EndsCross);
    }
    let span = |ts: &[f64; 4]| {
        let (lo, hi) = ts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &t| (lo.min(t), hi.max(t)));
        let slants = hi - lo > 1e-9 * (1.0 + lo.abs());
        if slants { (lo, hi, true) } else { (lo, lo, false) }
    };
    let (s_lo, s_hi, s_cut) = span(&s);
    let (e_lo, e_hi, e_cut) = span(&e);
    // A slanted end: run the section past it, so the cut in its plane meets material everywhere.
    let from = if s_cut { s_lo - (s_hi - s_lo) - 1.0 } else { s_lo };
    let to = if e_cut { e_hi + (e_hi - e_lo) + 1.0 } else { e_hi };
    Ok(Extent { from, to, cut: [s_cut, e_cut] })
}

/// The end (0 the start, 1 the end) of a member whose axis is `axis` that moves to a target
/// crossing it at `t`: the nearer one, or the one asked for.
fn which_end(t: f64, axis: &Axis, end: End) -> usize {
    match end {
        End::Start => 0,
        End::End => 1,
        End::Nearer => usize::from((t - axis.t0).abs() > (t - axis.t1).abs()),
    }
}

/// The end of `m` (axis `axis`) that moves to `plane`, and where it is then cut: `gap` short of
/// `plane`, its normal out of the member. `None` when `m` runs along `plane`.
#[must_use]
pub fn to_plane(m: &Member, axis: &Axis, end: End, plane: &Plane, gap: f64) -> Option<(usize, Cut)> {
    cut_at(m, axis, end, plane.origin, plane.normal(), gap)
}

/// [`to_plane`] of the plane through `o` with normal `n` (any length).
fn cut_at(m: &Member, axis: &Axis, end: End, o: Vec3, n: Vec3, gap: f64) -> Option<(usize, Cut)> {
    let t = crossing_at(m.dir, axis.centre, o, n).ok()?;
    let which = which_end(t, axis, end);
    // The member stays on the side its kept end is: the normal turned towards it.
    let keep = if which == 0 { m.dir } else { -m.dir };
    let n = n.unitized()?;
    let n = if n.dot(keep) < 0.0 { -n } else { n };
    Some((which, Cut { origin: o + n * gap, normal: -n }))
}

/// The end of `m` (axis `axis`) that moves to the plane square to it through `at`, and where it
/// is then cut: `gap` short of that plane, its normal out of the member. `None` for a point that
/// is not finite.
#[must_use]
pub fn to_point(m: &Member, axis: &Axis, end: End, at: Vec3, gap: f64) -> Option<(usize, Cut)> {
    cut_at(m, axis, end, at, m.dir, gap)
}

/// The end of `m` (axis `axis`) that moves to the plane through the line at `at` along `along`
/// that comes nearest square to `m`: its normal is `m`'s direction less its part along the line,
/// so a line square to `m` gives a square end and a slanted line a slanted end through it. Cut
/// `gap` short of that plane, its normal out of the member.
///
/// # Errors
/// [`Refusal::RunsAlong`] when the line runs along `m` (no such plane crosses it), and
/// [`Refusal::Degenerate`] when `along` has no direction.
pub fn to_line(m: &Member, axis: &Axis, end: End, at: Vec3, along: Vec3, gap: f64) -> Result<Option<(usize, Cut)>, Refusal> {
    let along = along.unitized().ok_or(Refusal::Degenerate)?;
    let n = m.dir - along * m.dir.dot(along);
    if !(n.length() >= MIN_CROSSING) {
        return Err(Refusal::RunsAlong);
    }
    Ok(cut_at(m, axis, end, at, n, gap))
}

/// How far to move copies of a coping target so that together they stand `gap` off each of its
/// flat faces (unit outward `normals`, repeats allowed) and off each corner between two of them:
/// one move `gap` along each distinct normal, and for each pair of them less than 120° apart the
/// move to where the two faces' offsets meet, `gap (a + b) / (1 + a·b)`, which fills the corner
/// square. Cutting a member by the target and every moved copy leaves it `gap` clear of the
/// target's flat faces without offsetting the target (a channel's root rounds that the offset
/// cannot build).
///
/// shortcut: every pair is taken, not only faces sharing an edge, so a face lying between two
/// others (a chamfer between two square faces) can stand off up to √2 × `gap`; pair by shared
/// edges once callers have the adjacency.
#[must_use]
pub fn gap_moves(normals: &[[f64; 3]], gap: f64) -> Vec<[f64; 3]> {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut distinct: Vec<[f64; 3]> = Vec::new();
    for n in normals {
        if n.iter().all(|x| x.is_finite()) && !distinct.iter().any(|d| dot(*d, *n) > 1.0 - 1e-9) {
            distinct.push(*n);
        }
    }
    let mut moves: Vec<[f64; 3]> = distinct.iter().map(|n| n.map(|x| x * gap)).collect();
    for (i, a) in distinct.iter().enumerate() {
        for b in distinct.iter().skip(i + 1) {
            let c = dot(*a, *b);
            if c > -0.5 {
                let k = gap / (1.0 + c);
                moves.push([(a[0] + b[0]) * k, (a[1] + b[1]) * k, (a[2] + b[2]) * k]);
            }
        }
    }
    moves
}

/// [`RunOn`] of `m` (axis `axis`) to a body whose box runs `lo` to `hi` (world): the end nearer
/// the box's middle, or the one asked for, run on a section's reach (the section box's diagonal)
/// past the farthest of the box's corners along the line, never shortened. `inside` is a point in
/// the section's material, in its frame's coordinates (a tube's wall, not its bore).
#[must_use]
pub fn run_on(m: &Member, axis: &Axis, end: End, lo: Vec3, hi: Vec3, inside: Vec2) -> RunOn {
    let along = |p: Vec3| (p - axis.centre).dot(m.dir);
    let corners = [
        Vec3::new(lo.x, lo.y, lo.z),
        Vec3::new(hi.x, lo.y, lo.z),
        Vec3::new(lo.x, hi.y, lo.z),
        Vec3::new(hi.x, hi.y, lo.z),
        Vec3::new(lo.x, lo.y, hi.z),
        Vec3::new(hi.x, lo.y, hi.z),
        Vec3::new(lo.x, hi.y, hi.z),
        Vec3::new(hi.x, hi.y, hi.z),
    ];
    let middle = Vec3::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5, (lo.z + hi.z) * 0.5);
    let which = which_end(along(middle), axis, end);
    let reach = Vec2::new(m.hi.x - m.lo.x, m.hi.y - m.lo.y).length();
    let ts = corners.map(along);
    let (t, out) = if which == 0 {
        (ts.iter().copied().fold(axis.t0, f64::min) - reach, -m.dir)
    } else {
        (ts.iter().copied().fold(axis.t1, f64::max) + reach, m.dir)
    };
    let inward = reach.min(axis.length * 0.5);
    let (keep, past) = if which == 0 { (axis.t1 - inward, t + reach * 0.5) } else { (axis.t0 + inward, t - reach * 0.5) };
    // The section frame's normal runs along the line from its start, where `t` counts from.
    RunOn {
        which,
        cut: Cut { origin: axis.centre + m.dir * t, normal: out },
        keep: to_world(&m.frame, inside, keep),
        past: to_world(&m.frame, inside, past),
    }
}

/// The end of `m` (axis `axis`) that butts against a side of `target` (axis `target_axis`), and
/// where it is then cut: `gap` short of that side, its normal out of `m`. No side asked
/// for: the side `m`'s kept end lies beyond. `None` when `m`'s middle line runs alongside
/// `target`, or misses its section or its length.
///
/// # Errors
/// [`Refusal::FacesAway`] when the side asked for faces away from `m`.
pub fn butt(
    m: &Member,
    axis: &Axis,
    end: End,
    target: &Member,
    target_axis: &Axis,
    side: Option<Side>,
    gap: f64,
) -> Result<Option<(usize, Cut)>, Refusal> {
    let (d, td) = (m.dir, target.dir);
    if !(d.cross(td).len2() > ALONGSIDE) {
        return Ok(None);
    }
    // Where the two middle lines come closest: along `m` from its centre, along the target from
    // its.
    let Some((t, s)) = line_line_closest_point(axis.centre, d, target_axis.centre, td) else {
        return Ok(None);
    };
    // That point must lie in the target's section and along its length.
    let uv = target.frame.to_local(axis.centre + d * t);
    let size = Vec2::new(target.hi.x - target.lo.x, target.hi.y - target.lo.y).length();
    let tol = 1e-6 * (1.0 + size + target.length);
    let inside = uv.x >= target.lo.x - tol
        && uv.x <= target.hi.x + tol
        && uv.y >= target.lo.y - tol
        && uv.y <= target.hi.y + tol
        && s >= target_axis.t0 - tol
        && s <= target_axis.t1 + tol;
    if !inside {
        return Ok(None);
    }
    let which = which_end(t, axis, end);
    let keep = if which == 0 { d } else { -d };
    let (o, x, y) = (target.frame.origin, target.frame.x, target.frame.y);
    let sides = [
        (Side::Right, x, o + x * target.hi.x),
        (Side::Left, -x, o + x * target.lo.x),
        (Side::Top, y, o + y * target.hi.y),
        (Side::Bottom, -y, o + y * target.lo.y),
    ];
    let pick = match side {
        Some(want) => sides.iter().find(|(s, _, _)| *s == want),
        None => sides.iter().max_by(|a, b| a.1.dot(keep).total_cmp(&b.1.dot(keep))),
    };
    let Some(&(_, n, q)) = pick else {
        return Ok(None);
    };
    if !(n.dot(keep) >= MIN_CROSSING) {
        return Err(Refusal::FacesAway);
    }
    // The cut faces out of the member: back towards the target.
    Ok(n.unitized().map(|n| (which, Cut { origin: q + n * gap, normal: -n })))
}
