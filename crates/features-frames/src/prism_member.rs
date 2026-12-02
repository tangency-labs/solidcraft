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

use super::profile::{axes, to_local, to_world};
use crate::eval::Frame;
use crate::geom::geom_utility::p1::{line_line_closest_point, line_plane_intersect};
use crate::geom::vector3d::{Point3, Vec3};
use crate::math::{Point2, Vec2};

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

/// A member laid out: its section's frame at the line's start (the profile's own origin at the
/// frame's origin, `x × y` along the line), the line's unit direction and length, and the
/// section's bounding box in the frame's coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    /// The section's frame at the line's start.
    pub frame: Frame,
    /// The line's unit direction.
    pub dir: Vec3,
    /// The line's length.
    pub length: f64,
    /// The section box's low corner, in the frame's coordinates.
    pub lo: Point2,
    /// Its high corner.
    pub hi: Point2,
}

/// Why a member, or an end of it, can't be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The line has no length, or the section box is empty.
    Degenerate,
    /// An end's plane runs along the member.
    RunsAlong,
    /// An end's plane isn't finite, runs along the member, or faces into it (a start's normal
    /// points back along the line, an end's on along it).
    WrongWay,
    /// An end would reach more than [`MAX_REACH`] from the line's start.
    TooFar,
    /// The ends cross inside the section: nothing of the member is left.
    EndsCross,
    /// The side asked for of the target member faces away from the member butted against it.
    FacesAway,
}

/// Which end moves: the one nearer the target, or the start or the end of the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The end nearer the target.
    Nearer,
    /// The line's start.
    Start,
    /// The line's end.
    End,
}

/// A side of a member's section box, in its frame's x and y (`Right` is +x, `Top` +y).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// +x.
    Right,
    /// -x.
    Left,
    /// +y.
    Top,
    /// -y.
    Bottom,
}

/// A member's middle line (through the middle of its section box): its point at the line's
/// start, how far along the line from there each end crosses it, and the length between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    /// The middle line's point at the line's start.
    pub centre: Point3,
    /// Where the start crosses it, along the line from `centre`.
    pub t0: f64,
    /// Where the end crosses it.
    pub t1: f64,
    /// The length between them, `t1 - t0`.
    pub length: f64,
}

/// Where an end is cut: a point on its plane and the plane's unit normal, out of the member. The
/// plane's in-plane axes are the caller's to choose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// A point on the plane.
    pub origin: Point3,
    /// The unit normal, out of the member.
    pub normal: Vec3,
}

/// The range along the line a member's section is extruded over, and which ends (start, end)
/// are then cut at a slant in their planes. A square end is the range's own end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    /// Where the extrusion starts, along the line from the section's frame.
    pub from: f64,
    /// Where it ends.
    pub to: f64,
    /// Whether the start and the end are cut at a slant.
    pub cut: [bool; 2],
}

impl Member {
    /// The member along the line from `start` to `end`, its section in `frame` with the box
    /// `lo`..`hi`.
    ///
    /// # Errors
    /// [`Refusal::Degenerate`] when the line has no length, the box is empty, a number is not
    /// finite or the frame's axes are not unit and square to each other (to [`FRAME_TOLERANCE`]).
    pub fn along(
        frame: Frame,
        start: Point3,
        end: Point3,
        lo: Point2,
        hi: Point2,
    ) -> Result<Self, Refusal> {
        let length = start.distance(end);
        let dir = (end - start).unitize().map_err(|_| Refusal::Degenerate)?;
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
    pub fn from_parts(
        frame: Frame,
        dir: Vec3,
        length: f64,
        lo: Point2,
        hi: Point2,
    ) -> Result<Self, Refusal> {
        Self::checked(frame, dir, length, lo, hi)
    }

    /// The member of these fields, when they are sound: the checks [`Member::along`] and
    /// [`Member::from_parts`] share.
    fn checked(
        frame: Frame,
        dir: Vec3,
        length: f64,
        lo: Point2,
        hi: Point2,
    ) -> Result<Self, Refusal> {
        let finite = [frame.origin, frame.x_axis, frame.y_axis]
            .iter()
            .flatten()
            .chain(&[length, lo.x, lo.y, hi.x, hi.y])
            .all(|v| v.is_finite());
        let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
        // NaN compares false, so a non-finite vector is refused here.
        let unit = |v: Vec3| (v.length() - 1.0).abs() <= FRAME_TOLERANCE;
        let square = x.dot(y).abs() <= FRAME_TOLERANCE;
        if !(finite
            && unit(x)
            && unit(y)
            && square
            && unit(dir)
            && length > 0.0
            && lo.x <= hi.x
            && lo.y <= hi.y)
        {
            return Err(Refusal::Degenerate);
        }
        Ok(Self {
            frame,
            dir,
            length,
            lo,
            hi,
        })
    }

    /// The middle of the section box.
    fn middle(&self) -> Point2 {
        Vec2::new((self.lo.x + self.hi.x) * 0.5, (self.lo.y + self.hi.y) * 0.5)
    }

    /// The section box's corners at the line's start, in one order for both ends.
    fn corners(&self) -> [Point3; 4] {
        let (lo, hi) = (self.lo, self.hi);
        [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]
            .map(|c| to_world(&self.frame, c, 0.0))
    }
}

/// How far along `dir` from `p` the line crosses `plane`.
fn crossing(dir: Vec3, p: Point3, plane: &Frame) -> Result<f64, Refusal> {
    let (o, _, _, n) = axes(plane);
    crossing_at(dir, p, o, n)
}

/// [`crossing`] of the plane through `o` with normal `n`.
fn crossing_at(dir: Vec3, p: Point3, o: Point3, n: Vec3) -> Result<f64, Refusal> {
    if !(n.dot(dir).abs() >= MIN_CROSSING) {
        return Err(Refusal::RunsAlong);
    }
    line_plane_intersect(p, dir, o, n).map_err(|_| Refusal::RunsAlong)
}

/// The middle line of `m` and where its `ends` (start, end: a plane each, or square at the line's
/// end) cross it.
///
/// # Errors
/// [`Refusal::RunsAlong`] when an end's plane runs along the member.
pub fn axis(m: &Member, ends: &[Option<Frame>; 2]) -> Result<Axis, Refusal> {
    let centre = to_world(&m.frame, m.middle(), 0.0);
    let at = |end: &Option<Frame>, default: f64| match end {
        None => Ok(default),
        Some(plane) => crossing(m.dir, centre, plane),
    };
    let [start, end] = ends;
    let (t0, t1) = (at(start, 0.0)?, at(end, m.length)?);
    Ok(Axis {
        centre,
        t0,
        t1,
        length: t1 - t0,
    })
}

/// The range `m`'s section is extruded over for its `ends` (normals out of the member), and which
/// ends are cut at a slant. The ends must leave the whole section between them: their separation
/// is affine over the section, so the box's corresponding corners decide it, even where two
/// slanted ends overlap along the line.
///
/// # Errors
/// [`Refusal::WrongWay`], [`Refusal::TooFar`] or [`Refusal::EndsCross`].
pub fn extent(m: &Member, ends: &[Option<Frame>; 2]) -> Result<Extent, Refusal> {
    let corners = m.corners();
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    // How far along the line an end plane is at each corner.
    let reach = |end: &Option<Frame>, default: f64, start: bool| -> Result<[f64; 4], Refusal> {
        let Some(plane) = end else {
            return Ok([default; 4]);
        };
        let (o, _, _, n) = axes(plane);
        let nd = n.dot(m.dir);
        if !(finite(n) && finite(o) && nd.abs() >= MIN_CROSSING) || (nd < 0.0) != start {
            return Err(Refusal::WrongWay);
        }
        let mut out = [default; 4];
        for (t, c) in out.iter_mut().zip(corners) {
            *t = line_plane_intersect(c, m.dir, o, n).map_err(|_| Refusal::WrongWay)?;
        }
        Ok(out)
    };
    let [start, end] = ends;
    let s = reach(start, 0.0, true)?;
    let e = reach(end, m.length, false)?;
    if !s
        .iter()
        .chain(&e)
        .all(|t| t.is_finite() && t.abs() <= MAX_REACH)
    {
        return Err(Refusal::TooFar);
    }
    if !s.iter().zip(&e).all(|(a, b)| b - a > MIN_LENGTH) {
        return Err(Refusal::EndsCross);
    }
    let span = |ts: &[f64; 4]| {
        let (lo, hi) = ts
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &t| {
                (lo.min(t), hi.max(t))
            });
        let slants = hi - lo > 1e-9 * (1.0 + lo.abs());
        if slants {
            (lo, hi, true)
        } else {
            (lo, lo, false)
        }
    };
    let (s_lo, s_hi, s_cut) = span(&s);
    let (e_lo, e_hi, e_cut) = span(&e);
    // A slanted end: run the section past it, so the cut in its plane meets material everywhere.
    let from = if s_cut {
        s_lo - (s_hi - s_lo) - 1.0
    } else {
        s_lo
    };
    let to = if e_cut {
        e_hi + (e_hi - e_lo) + 1.0
    } else {
        e_hi
    };
    Ok(Extent {
        from,
        to,
        cut: [s_cut, e_cut],
    })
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
pub fn to_plane(
    m: &Member,
    axis: &Axis,
    end: End,
    plane: &Frame,
    gap: f64,
) -> Option<(usize, Cut)> {
    let (o, _, _, n) = axes(plane);
    cut_at(m, axis, end, o, n, gap)
}

/// [`to_plane`] of the plane through `o` with normal `n` (any length).
fn cut_at(m: &Member, axis: &Axis, end: End, o: Point3, n: Vec3, gap: f64) -> Option<(usize, Cut)> {
    let t = crossing_at(m.dir, axis.centre, o, n).ok()?;
    let which = which_end(t, axis, end);
    // The member stays on the side its kept end is: the normal turned towards it.
    let keep = if which == 0 { m.dir } else { -m.dir };
    let n = n.unitize().ok()?;
    let n = if n.dot(keep) < 0.0 { -n } else { n };
    Some((
        which,
        Cut {
            origin: o + n * gap,
            normal: -n,
        },
    ))
}

/// The end of `m` (axis `axis`) that moves to the plane square to it through `at`, and where it
/// is then cut: `gap` short of that plane, its normal out of the member. `None` for a point that
/// is not finite.
#[must_use]
pub fn to_point(m: &Member, axis: &Axis, end: End, at: Point3, gap: f64) -> Option<(usize, Cut)> {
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
pub fn to_line(
    m: &Member,
    axis: &Axis,
    end: End,
    at: Point3,
    along: Vec3,
    gap: f64,
) -> Result<Option<(usize, Cut)>, Refusal> {
    let along = along.unitize().map_err(|_| Refusal::Degenerate)?;
    let n = m.dir - along * m.dir.dot(along);
    if !(n.length() >= MIN_CROSSING) {
        return Err(Refusal::RunsAlong);
    }
    Ok(cut_at(m, axis, end, at, n, gap))
}

/// Where a member is run on to be coped to a body in a box: the end that moves, its square cut
/// past the box, a point of the member's material to keep, and a point the cope must leave out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunOn {
    /// The end (0 the start, 1 the end) run on.
    pub which: usize,
    /// Its square cut, a section's reach past the box, its normal out of the member.
    pub cut: Cut,
    /// A point in the material near the other end (a section's reach in from it, or half way
    /// along a shorter member): the piece holding it is the one kept.
    pub keep: Point3,
    /// A point in the material half a section's reach short of the run-on cut, so past the box:
    /// still in the piece kept, the cope did not cut across the member.
    pub past: Point3,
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
pub fn run_on(m: &Member, axis: &Axis, end: End, lo: Point3, hi: Point3, inside: Point2) -> RunOn {
    let along = |p: Point3| (p - axis.centre).dot(m.dir);
    let corners = [
        Point3::new(lo.x, lo.y, lo.z),
        Point3::new(hi.x, lo.y, lo.z),
        Point3::new(lo.x, hi.y, lo.z),
        Point3::new(hi.x, hi.y, lo.z),
        Point3::new(lo.x, lo.y, hi.z),
        Point3::new(hi.x, lo.y, hi.z),
        Point3::new(lo.x, hi.y, hi.z),
        Point3::new(hi.x, hi.y, hi.z),
    ];
    let middle = Point3::new(
        (lo.x + hi.x) * 0.5,
        (lo.y + hi.y) * 0.5,
        (lo.z + hi.z) * 0.5,
    );
    let which = which_end(along(middle), axis, end);
    let reach = Vec2::new(m.hi.x - m.lo.x, m.hi.y - m.lo.y).length();
    let ts = corners.map(along);
    let (t, out) = if which == 0 {
        (ts.iter().copied().fold(axis.t0, f64::min) - reach, -m.dir)
    } else {
        (ts.iter().copied().fold(axis.t1, f64::max) + reach, m.dir)
    };
    let inward = reach.min(axis.length * 0.5);
    let (keep, past) = if which == 0 {
        (axis.t1 - inward, t + reach * 0.5)
    } else {
        (axis.t0 + inward, t - reach * 0.5)
    };
    // The section frame's normal runs along the line from its start, where `t` counts from.
    RunOn {
        which,
        cut: Cut {
            origin: axis.centre + m.dir * t,
            normal: out,
        },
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
    if !(d.cross(td).length_squared() > ALONGSIDE) {
        return Ok(None);
    }
    // Where the two middle lines come closest: along `m` from its centre, along the target from
    // its.
    let Ok((t, s)) = line_line_closest_point(axis.centre, d, target_axis.centre, td) else {
        return Ok(None);
    };
    // That point must lie in the target's section and along its length.
    let uv = to_local(&target.frame, axis.centre + d * t);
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
    let (o, x, y, _) = axes(&target.frame);
    let sides = [
        (Side::Right, x, o + x * target.hi.x),
        (Side::Left, -x, o + x * target.lo.x),
        (Side::Top, y, o + y * target.hi.y),
        (Side::Bottom, -y, o + y * target.lo.y),
    ];
    let pick = match side {
        Some(want) => sides.iter().find(|(s, _, _)| *s == want),
        None => sides
            .iter()
            .max_by(|a, b| a.1.dot(keep).total_cmp(&b.1.dot(keep))),
    };
    let Some(&(_, n, q)) = pick else {
        return Ok(None);
    };
    if !(n.dot(keep) >= MIN_CROSSING) {
        return Err(Refusal::FacesAway);
    }
    // The cut faces out of the member: back towards the target.
    Ok(n.unitize().ok().map(|n| {
        (
            which,
            Cut {
                origin: q + n * gap,
                normal: -n,
            },
        )
    }))
}
