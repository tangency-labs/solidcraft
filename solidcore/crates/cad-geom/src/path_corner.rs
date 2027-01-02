//! Where the two sides of a swept band meet at a sharp corner of its path ([`PathCorner`]): the
//! mitre of a sweep at a corner between lines and arcs of one plane.
//!
//! A point of the section keeps its distance `d` from the path, so along each side of the corner
//! it runs on the path's curve moved `d` square to itself. On the inside of the corner the two
//! moved curves cross where the point is `d` from both sides: the mitre there is the locus of the
//! points equally far from the two sides. Between two lines that is the line halving the corner,
//! between a line and an arc a parabola (its focus the arc's centre), between two arcs an ellipse
//! or a hyperbola (its foci the two centres), each halving the corner where it starts. A plane in
//! its place leaves out what lies between the two (#40574). On the outside the section goes
//! straight on from both sides to the plane halving the corner, as at a corner between lines.
//!
//! The mitre is followed from the corner inward, a conic for each pair of path segments its feet
//! stand on, until the section reaches no farther or the two feet stand opposite each other, where
//! the distance stops growing and the corner's mitre with it. Past the end of a side it goes on
//! beside the straight line on from there, if it leaves the section soon; else (the two sides end
//! nearly parallel) only as far as the run is swept straight on past its next corner.
//!
//! Beside a free curve (an ellipse, a spline) the locus is no conic: that mitre is not known here.
//!
//! Where a sweep is cut on the plane halving the corner instead, that plane is a mitre only if each
//! side's walls come wholly past it before the side turns back toward it
//! ([`PathCorner::turns_back`]). Beside an arc that bends in tighter than the section reaches, part
//! of the section never comes past the plane: the walls behind it at the corner run on behind it
//! round the whole arc, and no cut on the plane parts the two.
//!
//! Between straight runs that plane stops holding where the section reaches so far to a side that a
//! run past the corner has no length left there: from that level on the runs that are left meet each
//! other ([`LostRuns`]).

use std::collections::BTreeSet;

use cad_values::{Loop2, Plane, Seg2, Vec2, Vec3};

use crate::loop_corner::circles_cross;
use crate::path::PathSpan;
use crate::prelude::*;

/// One supporting line of an inward offset, in the path's plane.
#[derive(Clone, Copy)]
struct InsetLine {
    at: Vec2,
    way: Vec2,
}

impl InsetLine {
    fn meeting(self, next: Self) -> Option<Vec2> {
        let denominator = self.way.cross(next.way);
        if !denominator.is_finite() || denominator <= 0.0 {
            return None;
        }
        let at = self.at + self.way * ((next.at - self.at).cross(next.way) / denominator);
        at.is_finite().then_some(at)
    }

    /// The line `by` further inward.
    fn deeper(self, by: f64) -> Self {
        Self {
            at: self.at + self.way.perp() * by,
            ..self
        }
    }

    /// Whether nothing is left of it between its neighbours.
    fn consumed(self, before: Self, after: Self) -> Option<bool> {
        let (from, to) = (before.meeting(self)?, self.meeting(after)?);
        Some((to - from).dot(self.way) <= 0.0)
    }
}

/// Rebase a sweep beyond runs consumed on the inside of an open convex chain of lines.
/// The section stays at its original world coordinates; only the path moves inward.
///
/// At inward distance `d`, adjacent supporting lines meet at their intersection. A line whose
/// exit precedes its entry has disappeared: remove it and intersect its neighbours instead.
/// The stack computes that envelope, including successive disappearances. Offsetting this
/// convex envelope again by `u` gives the original envelope at `d + u`, so carrying a section
/// wholly at or beyond `d` along it gives the same sweep, without an empty intermediate solid.
///
/// `d` is a lower bound on the section's inward coordinate, from its curve boxes (not samples).
/// No run left at `d` may disappear before the section's far side: past that distance other runs
/// meet than at the section's near side, which one path cannot say.
/// Only a chain turning one way by less than half a turn, with the section square to its start,
/// is handled here. Returns `None` when no run disappears, when either free end is consumed,
/// when another run disappears within the section, or when these conditions are not met; the caller keeps its original construction then.
/// All work is bounded by 1000 path segments and the supplied section's curve bounds.
#[must_use]
pub fn inset_past_consumed_runs(
    path: &[PathSpan],
    plane: &Plane,
    section: &[Seg2],
) -> Option<Vec<PathSpan>> {
    if !(3..=1000).contains(&path.len()) || section.is_empty() {
        return None;
    }
    let PathSpan::Line { a: start, b } = *path.first()? else {
        return None;
    };
    let PathSpan::Line { a, b: end } = *path.last()? else {
        return None;
    };
    let first = (b - start).normalized()?;
    let last = (end - a).normalized()?;
    let axis = first.cross(last).normalized()?;
    let inward = axis.cross(first);
    if plane.x.dot(first) != 0.0
        || plane.y.dot(first) != 0.0
        || (plane.origin - start).dot(first) != 0.0
    {
        return None;
    }
    let base = (plane.origin - start).dot(inward);
    let (x, y) = (plane.x.dot(inward), plane.y.dot(inward));
    let (mut distance, mut far) = (f64::INFINITY, f64::NEG_INFINITY);
    for curve in section {
        let bounds = curve.bounds();
        if !bounds.min.is_finite() || !bounds.max.is_finite() {
            return None;
        }
        let lo = base
            + (bounds.min.x * x).min(bounds.max.x * x)
            + (bounds.min.y * y).min(bounds.max.y * y);
        let hi = base
            + (bounds.min.x * x).max(bounds.max.x * x)
            + (bounds.min.y * y).max(bounds.max.y * y);
        if !lo.is_finite() || !hi.is_finite() {
            return None;
        }
        distance = distance.min(lo);
        far = far.max(hi);
    }
    if !distance.is_finite() || distance <= 0.0 {
        return None;
    }
    let local = |p: Vec3| Vec2::new((p - start).dot(first), (p - start).dot(inward));
    let mut lines: Vec<InsetLine> = Vec::new();
    let mut previous = start;
    let mut previous_way = first;
    for (i, span) in path.iter().enumerate() {
        let PathSpan::Line { a, b } = *span else {
            return None;
        };
        let way = (b - a).normalized()?;
        if a != previous
            || (b - start).dot(axis) != 0.0
            || way.dot(first + last) <= 0.0
            || (i > 0 && previous_way.cross(way).dot(axis) <= 0.0)
        {
            return None;
        }
        let direction = Vec2::new(way.dot(first), way.dot(inward)).normalized()?;
        lines.push(InsetLine {
            at: local(a) + direction.perp() * distance,
            way: direction,
        });
        previous = b;
        previous_way = way;
        // Each pass removes one support; each support is pushed and popped at most once.
        for _ in 0..path.len() {
            let n = lines.len();
            if n < 3 {
                break;
            }
            let before = *lines.get(n - 3)?;
            let middle = *lines.get(n - 2)?;
            let after = *lines.get(n - 1)?;
            if !middle.consumed(before, after)? {
                break;
            }
            lines.pop()?;
            lines.pop()?;
            lines.push(after);
        }
    }
    if lines.len() == path.len() {
        return None;
    }
    // A run's length goes linearly with the distance: one left at both sides is left between.
    let neighbours = lines
        .iter()
        .zip(lines.iter().skip(1).zip(lines.iter().skip(2)));
    for (before, (middle, after)) in neighbours {
        let [before, middle, after] = [before, middle, after].map(|l| l.deeper(far - distance));
        if middle.consumed(before, after)? {
            return None;
        }
    }
    let world = |p: Vec2| start + first * p.x + inward * p.y;
    let mut from = Vec2::new(0.0, distance);
    let mut result = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let to = match lines.get(i + 1) {
            Some(next) => line.meeting(*next)?,
            None => local(end) + line.way.perp() * distance,
        };
        let length = (to - from).dot(line.way);
        if !length.is_finite() || length <= 0.0 {
            return None;
        }
        result.push(PathSpan::Line {
            a: world(from),
            b: world(to),
        });
        from = to;
    }
    Some(result)
}

/// How far two segments of one side may be out of tangent, radians, and a segment out of the
/// corner's plane.
const SMOOTH: f64 = 1e-7;

/// A mitre that leaves the plane halving the corner by no more than this (mm) is that plane.
const FLAT: f64 = 1e-6;

/// How far a mitre may leave the plane halving the corner (mm, and as a share of what the section
/// reaches in) where the plane still gives the sweep's volume: what one run loses to it the other
/// keeps, all but about a hundred-thousandth of the whole or less.
const NEAR_PLANE: (f64, f64) = (5e-3, 3e-3);

/// How far past a side's end its mitre may go on to leave the section, in what the section reaches
/// in: enough for a path that turns by up to 150 degrees between lines.
const GOES_ON: f64 = 4.0;

/// Two feet stand opposite each other at the end of a segment where the directions in from them are
/// opposite but for this (radians): the joints of a smooth side may be out of tangent by as much.
const OPPOSED: f64 = 1e-3;

/// Two runs this near in line (the sine of the angle between them) cross too far off to say where
/// their mitre lies: it is followed from a point known to lie on it.
const NEARLY_IN_LINE: f64 = 1e-3;

/// Lengths no edge of a cut is made for (mm).
const NO_LENGTH: f64 = 1e-9;

/// The side of a corner: the path before it or after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CornerSide {
    /// The path that comes into the corner.
    Before,
    /// The path that leaves it.
    After,
}

/// How far a section reaches from the corner: along [`PathCorner::inward`] and against it, along
/// [`PathCorner::axis`] and against it.
#[derive(Clone, Copy, Debug)]
pub struct SectionReach {
    /// Toward the inside of the corner.
    pub inner: f64,
    /// Toward the outside.
    pub outer: f64,
    /// Along the corner's axis.
    pub up: f64,
    /// Against the corner's axis.
    pub down: f64,
}

/// What a corner's mitre takes from the sweep along one side: the prism of `outline` on `plane`,
/// `height` high along `direction`.
#[derive(Clone, Debug)]
pub struct MitreCut {
    /// The plane of the outline, square to the corner's axis.
    pub plane: Plane,
    /// The outline, counter-clockwise on `plane`.
    pub outline: Loop2,
    /// The unit direction of the prism: the plane's normal.
    pub direction: Vec3,
    /// How high the prism is.
    pub height: f64,
    /// Whether the mitre lies so near the plane halving the corner that a cut on that plane gives
    /// the same volume, but for about a hundred-thousandth or less.
    pub near_plane: bool,
}

impl MitreCut {
    /// The lowest and the highest coordinates of the outline's corners on `plane`.
    #[must_use]
    pub fn extent(&self) -> [Vec2; 2] {
        let start = [Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN)];
        let corners = self.outline.segs.iter().map(Seg2::start);
        corners.fold(start, |[low, high], q| {
            [
                Vec2::new(low.x.min(q.x), low.y.min(q.y)),
                Vec2::new(high.x.max(q.x), high.y.max(q.y)),
            ]
        })
    }
}

/// Where part of a section is left behind the plane halving a corner along one of its sides.
#[derive(Clone, Copy, Debug)]
enum Behind {
    /// The path turns back toward the plane at this point.
    TurnsBack(Vec3),
    /// The side ends at this point.
    Ends(Vec3),
}

/// An arc of a [`Step`]: its angle at the end nearer the corner, the angle it turns by going
/// away from the corner, and 1 where its centre lies on the inside of the corner, else -1.
#[derive(Clone, Copy, Debug)]
struct Round {
    center: Vec2,
    radius: f64,
    start: f64,
    turn: f64,
    toward: f64,
}

/// A path segment followed away from the corner, on the corner's plane.
#[derive(Clone, Copy, Debug)]
struct Step {
    from: Vec2,
    to: Vec2,
    /// The unit directions at its two ends, going away from the corner.
    ways: [Vec2; 2],
    /// 1 where the inside of the corner is on the left going away from it, else -1.
    left: f64,
    length: f64,
    round: Option<Round>,
}

impl Step {
    /// `seg` followed away from the corner; `None` for a segment that is no line or arc.
    fn new(seg: &Seg2, left: f64) -> Option<Step> {
        let round = match *seg {
            Seg2::Line { .. } => None,
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => Some(Round {
                center,
                radius,
                start,
                turn: sweep,
                toward: (left * sweep).signum(),
            }),
            _ => return None,
        };
        let (from, to) = (seg.start(), seg.end());
        let length = round.map_or_else(|| from.dist(to), |r| r.radius * r.turn.abs());
        (length > NO_LENGTH && length.is_finite()).then_some(Step {
            from,
            to,
            ways: [
                seg.start_tangent().normalized()?,
                seg.end_tangent().normalized()?,
            ],
            left,
            length,
            round,
        })
    }

    /// The straight line on past the segment's far end, `length` long.
    fn beyond(&self, length: f64) -> Step {
        Step {
            from: self.to,
            to: self.to + self.ways[1] * length,
            ways: [self.ways[1]; 2],
            length,
            round: None,
            ..*self
        }
    }

    /// The unit normals toward the inside at its two ends.
    fn normals(&self) -> [Vec2; 2] {
        self.ways.map(|w| w.perp() * self.left)
    }

    /// How far inside the path `p` lies, measured from this segment carried on along its line or
    /// circle.
    fn level(&self, p: Vec2) -> f64 {
        match self.round {
            None => (p - self.from).dot(self.normals()[0]),
            Some(r) => r.toward * (r.radius - p.dist(r.center)),
        }
    }

    /// The unit direction [`Step::level`] grows in at `p`.
    fn inward(&self, p: Vec2) -> Option<Vec2> {
        match self.round {
            None => Some(self.normals()[0]),
            Some(r) => Some((r.center - p).normalized()? * r.toward),
        }
    }

    /// How far along the segment, from its end nearer the corner, the foot of `p` lies: negative
    /// before that end on a line, past the segment's length there on an arc.
    fn along(&self, p: Vec2) -> f64 {
        match self.round {
            None => (p - self.from).dot(self.ways[0]),
            Some(r) => {
                let (u, v) = (self.from - r.center, p - r.center);
                let turned =
                    crate::det::atan2(u.cross(v), u.dot(v)) * if r.turn < 0.0 { -1.0 } else { 1.0 };
                // (a foot that far before the start is at the start: the joints are only that smooth)
                let whole = if turned < -10.0 * SMOOTH {
                    turned + std::f64::consts::TAU
                } else {
                    turned.max(0.0)
                };
                whole * r.radius
            }
        }
    }

    /// The circle of the points at `level`, by its centre and radius; `None` for a line.
    fn circle_at(&self, level: f64) -> Option<(Vec2, f64)> {
        self.round.map(|r| (r.center, r.radius - r.toward * level))
    }

    /// The segment moved in to `level`, from the foot `along` it back to its end nearer the
    /// corner.
    fn moved_back(&self, level: f64, along: f64) -> Seg2 {
        match self.round {
            None => {
                let b = self.from + self.normals()[0] * level;
                Seg2::Line {
                    a: b + self.ways[0] * along,
                    b,
                }
            }
            Some(r) => {
                let turned = r.turn * (along / self.length);
                Seg2::Arc {
                    center: r.center,
                    radius: r.radius - r.toward * level,
                    start: r.start + turned,
                    sweep: -turned,
                }
            }
        }
    }

    /// How far in from the far end of `self`, square to it, a point lies as far from `other`.
    fn level_over_end(&self, other: &Step) -> f64 {
        let n = self.normals()[1];
        match other.round {
            None => {
                let m = other.normals()[0];
                m.dot(self.to - other.from) / (1.0 - m.dot(n))
            }
            Some(r) => {
                // |e + n t| = radius - toward t, e from the centre: the squares of t cancel
                let e = self.to - r.center;
                (r.radius - e.len()) * (r.radius + e.len())
                    / (2.0 * (e.dot(n) + r.toward * r.radius))
            }
        }
    }
}

/// The points at `level` from both segments.
fn both_at(a: &Step, b: &Step, level: f64) -> Vec<Vec2> {
    let line_circle = |l: &Step, c: Vec2, r: f64| {
        let foot = c - l.normals()[0] * (l.level(c) - level);
        let half = (r - c.dist(foot)) * (r + c.dist(foot));
        if half < 0.0 {
            return Vec::new();
        }
        let half = l.ways[0] * half.sqrt();
        vec![foot - half, foot + half]
    };
    let positive = |(_, r): &(Vec2, f64)| *r > 0.0;
    match (a.circle_at(level), b.circle_at(level)) {
        (None, None) => {
            let (n, m) = (a.normals()[0], b.normals()[0]);
            let det = n.cross(m);
            let (p, q) = (level + n.dot(a.from), level + m.dot(b.from));
            vec![(m.perp() * -p + n.perp() * q) * (1.0 / det)]
        }
        (None, Some(c)) if positive(&c) => line_circle(a, c.0, c.1),
        (Some(c), None) if positive(&c) => line_circle(b, c.0, c.1),
        (Some(c), Some(e)) if positive(&c) && positive(&e) => {
            circles_cross(c.0, c.1, e.0, e.1, 0.0, a.from).map_or_else(Vec::new, |p| {
                // and its mirror image in the line of the centres
                let u = (e.0 - c.0).normalized().unwrap_or(Vec2::ZERO);
                let w = p - c.0;
                vec![p, c.0 + u * (2.0 * w.dot(u)) - w]
            })
        }
        _ => Vec::new(),
    }
}

/// The points whose feet on the two segments stand opposite each other, each with its level.
fn opposite(a: &Step, b: &Step) -> Vec<(Vec2, f64)> {
    let line_arc = |l: &Step, r: Round| {
        let h = l.level(r.center);
        let level = 0.5 * (h + r.toward * r.radius);
        vec![(r.center + l.normals()[0] * (level - h), level)]
    };
    match (a.round, b.round) {
        (None, None) => Vec::new(),
        (None, Some(r)) => line_arc(a, r),
        (Some(r), None) => line_arc(b, r),
        (Some(r), Some(q)) => {
            let Some(u) = (q.center - r.center).normalized() else {
                return Vec::new();
            };
            let apart = r.center.dist(q.center);
            [1.0, -1.0]
                .into_iter()
                .map(|s| {
                    let t = -r.toward * q.toward * s;
                    let level = 0.5 * r.toward * s * (s * r.radius - apart - t * q.radius);
                    (r.center + u * (s * (r.radius - r.toward * level)), level)
                })
                .collect()
        }
    }
}

/// The mitre between `a` and `b` from `p` to `q`, both equally far from the two: a line, or the
/// conic as a rational quadratic through both with its tangents there.
fn mitre_piece(a: &Step, b: &Step, p: Vec2, q: Vec2) -> Option<Seg2> {
    let straight = Some(Seg2::Line { a: p, b: q });
    let chord = (q - p).normalized()?;
    if a.round.is_none() && b.round.is_none() {
        return straight;
    }
    // square to the difference of the two directions the distances grow in
    let tangent = |x: Vec2| Some((a.inward(x)? - b.inward(x)?).normalized()?.perp());
    let (t, s) = (tangent(p)?, tangent(q)?);
    let det = t.cross(s);
    if det.abs() < 1e-12 {
        return (t.cross(chord).abs() < 1e-9).then_some(Seg2::Line { a: p, b: q });
    }
    let apex = p + t * ((q - p).cross(s) / det);
    if (apex - p).cross(chord).abs() < NO_LENGTH {
        return straight;
    }
    let w = if a.round.is_some() && b.round.is_some() {
        // The conic crosses the line from the chord's middle to the apex a share w / (1 + w)
        // of the way.
        let middle = p.lerp(q, 0.5);
        let nearer = |f: f64| {
            let x = middle.lerp(apex, f);
            a.level(x) - b.level(x)
        };
        let (mut lo, mut hi) = (0.0, 1.0);
        let at_middle = nearer(lo);
        if at_middle * nearer(hi) >= 0.0 {
            return None;
        }
        for _ in 0..100 {
            let mid = 0.5 * (lo + hi);
            if nearer(mid) * at_middle > 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let f = 0.5 * (lo + hi);
        f / (1.0 - f)
    } else {
        1.0 // a parabola
    };
    (w.is_finite() && w > 0.0).then_some(Seg2::Conic {
        a: p,
        apex,
        b: q,
        w,
    })
}

/// A corner's mitre on its inside: its pieces from the corner on, the point it ends at with its
/// level, the segments its feet stand on there, and the level the cuts reach to.
struct Mitre {
    /// The segments of each side it was followed beside.
    sides: [Vec<Step>; 2],
    /// Whether it ends because one of `sides` does, inside the section.
    short: bool,
    pieces: Vec<Seg2>,
    end: Vec2,
    level: f64,
    feet: [usize; 2],
    reach: f64,
}

/// A sharp corner between two smooth sides of a sweep's path, as far as each is made of lines and
/// arcs in the corner's plane.
#[derive(Clone, Debug)]
pub struct PathCorner {
    frame: Plane,
    axis: Vec3,
    /// Each side's segments, from the corner away.
    sides: [Vec<Step>; 2],
    /// Whether they are the whole side.
    whole: [bool; 2],
    /// How far the section is carried straight on past each side's far end.
    past: [f64; 2],
}

/// One run of the path between two of its corners, as [`LostRuns`] follows its offset outward.
#[derive(Clone, Copy, Debug)]
struct OffsetRun {
    /// The segments at its start and its end, each where it is a line in the path's plane: the
    /// same one for a straight run.
    first: Option<Step>,
    last: Option<Step>,
    /// The runs that meet its start and its end; `None` at a free end of the path.
    beside: [Option<usize>; 2],
    /// A point its start and its end pass, each with the level they do so at: the path's own
    /// corners at first, then where this run met the one that was left beside it.
    passes: [(Vec2, f64); 2],
    /// It goes on past the lines at its ends (into an arc, say). It is taken to last, and an end's
    /// mitre changes only while the end stays on its line.
    bends: bool,
    /// No mitre at its start or its end is changed: beside a segment that is no line in the plane
    /// (both ends of a straight run then), where the end leaves the line of a run that `bends`, at
    /// a run lost at a free end, or at one lost between two that face each other.
    fixed: [bool; 2],
    /// The run before it when it was lost.
    into: Option<usize>,
    /// Whether a run between opposite turns was lost at the corner at its end.
    opposite: bool,
    /// The bits of the level it is lost at beside the runs that meet it now.
    due: Option<u64>,
}

impl OffsetRun {
    /// Whether its start (`end` 0) or its end (`end` 1) still stands on its line at `p`.
    fn stays_on_line(&self, end: usize, p: Vec2) -> bool {
        if !self.bends {
            return true;
        }
        if end == 0 {
            self.first.is_some_and(|l| l.along(p) <= l.length - FLAT)
        } else {
            self.last.is_some_and(|l| l.along(p) >= FLAT)
        }
    }
}

/// The loss of one run ([`LostRuns`]).
#[derive(Clone, Copy, Debug)]
struct Loss {
    level: f64,
    /// Where its two ends meet then, and with them the runs beside it.
    meeting: Vec2,
}

/// The neighbouring runs lost in one place at one level ([`LostRuns`]): most often a single one.
#[derive(Clone, Debug)]
struct LostTogether {
    runs: Vec<usize>,
    meeting: Vec2,
    /// The two runs that meet there; `None` where these have no mitre to go on with.
    beside: Option<[usize; 2]>,
    /// Whether the path turns both ways on from the one of those two to the other.
    opposite: bool,
}

/// How one end of a straight run is cut where the section reaches so far to a side that runs
/// beside it have no length left there.
///
/// At the level `d` (how far to that side) a run lies on its line moved `d` square to itself, and
/// ends where that line crosses the moved lines of the two runs it meets: on the planes halving
/// its corners. With the turns `a` and `b` at its ends, positive toward the side, a run `L` long
/// is `L - d (tan(a/2) + tan(b/2))` long there. Where that comes to nothing the run is lost, and
/// from that level on the two runs beside it meet each other, on the plane halving the angle
/// between their own lines. That corner turns by `a + b`, so both of them have another length
/// from there on, and the next loss is found from it. A run is lost only if the sum of the two
/// tangents is positive, and then `a + b` is too: each new corner turns toward the side, and as
/// long as `a + b` is less than half a turn its two runs have a mitre.
///
/// Neighbours lost in the same place are lost together, as the two sides of an even V in the path
/// are: each of them has no length there, so neither can go on without the other. The two runs
/// beside them then turn by the sum of all the turns between, which may be nothing (they carry on
/// in line, and the plane between them is square to both) or away from the side.
///
/// So a run's end lies on one plane after another: up to the first loss beside it on the plane
/// halving its corner, from there to the next loss on the one it shares with the run it meets
/// then, and so on, each plane starting on the line where the last one was left. That holds for
/// any number of lost runs, in whatever order they go, and for a run that is lost later itself:
/// from its own loss on its start lies past its end, and nothing of it is left.
///
/// A run that starts or ends in a line and goes on in another way (into an arc, say) is met on that
/// line like a straight one, as long as the end stays on it as far as the cuts reach. Part of the
/// line is left then, so the run is not lost.
///
/// Left alone, as without this: a stretch of lost runs that all turn toward the side at both
/// ends (the runs beside them cover each other there), one where a run at the path's free end is
/// lost, one whose two outer runs come to face each other, and one beside a run that meets it in no
/// line of the plane, or whose end leaves its line.
#[derive(Clone, Debug)]
pub struct LostRuns {
    frame: Plane,
    /// Every segment's `left` is 1: a level counts as positive to the left of the path.
    runs: Vec<OffsetRun>,
    kept: usize,
    side: CornerSide,
    /// The run past the corner.
    past: usize,
    line: Step,
    corner: Vec2,
}

/// How a plane cutter changes after an offset run disappears.
#[derive(Clone, Debug)]
pub enum MitreAdjustment {
    /// Remove this prism from the cutter, extending the sweep run.
    Remove(MitreCut),
    /// Add this prism to the cutter, shortening the sweep run.
    Add(MitreCut),
}

impl LostRuns {
    /// The end of the run `kept` of `runs` (a path's runs from corner to corner, `closed` where the
    /// last meets the first at a corner): its far end for [`CornerSide::Before`], where it comes
    /// into the corner, its start for [`CornerSide::After`]. `None` at a free end of the path, where
    /// that run is no line in the path's plane at this end, and where the one past the corner is not
    /// a single line.
    #[must_use]
    pub fn new(
        runs: &[&[PathSpan]],
        closed: bool,
        kept: usize,
        side: CornerSide,
    ) -> Option<LostRuns> {
        let beside = |i: usize| {
            let before = if i > 0 {
                Some(i - 1)
            } else if closed {
                runs.len().checked_sub(1)
            } else {
                None
            };
            let after = if i + 1 < runs.len() {
                Some(i + 1)
            } else if closed {
                Some(0)
            } else {
                None
            };
            [before, after]
        };
        let [before, after] = beside(kept);
        let past = match side {
            CornerSide::Before => after?,
            CornerSide::After => before?,
        };
        let single = |i: usize| match runs.get(i).copied() {
            Some([span]) => Some(span),
            _ => None,
        };
        single(past)?;
        // The plane is that of the corner before the run past this one; where that run is the first
        // of an open path, that of this corner.
        let [before, _] = beside(past);
        let (before, middle) = match before {
            Some(before) => (before, past),
            None => (past, kept),
        };
        let middle = runs.get(middle)?.first()?;
        let (_, into) = runs.get(before)?.last()?.tangents()?;
        let (along, _) = middle.tangents()?;
        let axis = into.cross(along).normalized()?;
        let frame = Plane {
            origin: middle.start(),
            x: into,
            y: axis.cross(into),
        };
        let straight = |span: &PathSpan| match on_plane(span, &frame, axis) {
            Some(line @ Seg2::Line { .. }) => Step::new(&line, 1.0),
            _ => None,
        };
        let mut all: Vec<OffsetRun> = runs
            .iter()
            .enumerate()
            .map(|(i, spans)| OffsetRun {
                first: line_at_end(spans, 0).as_ref().and_then(straight),
                last: line_at_end(spans, 1).as_ref().and_then(straight),
                beside: beside(i),
                passes: [
                    spans.first().map(PathSpan::start),
                    spans.last().map(PathSpan::end),
                ]
                .map(|p| (p.map_or(Vec2::ZERO, |p| frame.to_local(p)), 0.0)),
                bends: spans.len() != 1,
                fixed: [false; 2],
                into: None,
                opposite: false,
                due: None,
            })
            .collect();
        let meet = |a: Option<Step>, b: Option<Step>| {
            a.zip(b).is_some_and(|(a, b)| {
                a.to.dist(b.from) <= FLAT && a.ways[0].cross(b.ways[0]) != 0.0
            })
        };
        let known: Vec<[bool; 2]> = all
            .iter()
            .map(|run| {
                let [before, after] = run.beside.map(|j| j.map(|j| all.get(j).copied()));
                let start = before.is_none_or(|b| meet(b.and_then(|b| b.last), run.first));
                let end = after.is_none_or(|a| meet(run.last, a.and_then(|a| a.first)));
                if run.bends {
                    [start, end]
                } else {
                    [run.first.is_some() && start && end; 2]
                }
            })
            .collect();
        for (run, known) in all.iter_mut().zip(known) {
            run.fixed = known.map(|k| !k);
        }
        let gone = all.get(past)?;
        Some(LostRuns {
            frame,
            line: match side {
                CornerSide::Before => all.get(kept)?.last?,
                CornerSide::After => all.get(kept)?.first?,
            },
            corner: match side {
                CornerSide::Before => gone.first?.from,
                CornerSide::After => gone.last?.to,
            },
            runs: all,
            kept,
            side,
            past,
        })
    }

    /// The path's corner at this end of the run.
    #[must_use]
    pub fn at(&self) -> Vec3 {
        self.frame.to_world(self.corner)
    }

    /// The unit direction square to the run toward the left of the path about
    /// [`LostRuns::axis`]: a section's `inner` reach here is along it, its `outer` one against it.
    #[must_use]
    pub fn inward(&self) -> Vec3 {
        let n = self.line.normals()[0];
        self.frame.x * n.x + self.frame.y * n.y
    }

    /// The prisms' axis, perpendicular to the path's plane.
    #[must_use]
    pub fn axis(&self) -> Vec3 {
        self.frame.x.cross(self.frame.y)
    }

    /// Whether the section at the corner is square to the run, so its points keep their signed
    /// offset and height all along the path.
    #[must_use]
    pub fn is_square(&self, section: &Plane) -> bool {
        let t = self.line.ways[0];
        let way = self.frame.x * t.x + self.frame.y * t.y;
        section
            .x
            .cross(section.y)
            .normalized()
            .is_some_and(|n| n.cross(way).len() <= SMOOTH)
            && section.height(self.at()).abs() <= FLAT
    }

    /// How far the end two runs share moves for each unit of the level on `side` (1 the left, -1
    /// the right): along the plane halving their corner, square to the one run at a free end.
    fn shift(before: Option<Step>, after: Option<Step>, side: f64) -> Option<Vec2> {
        let normal = |s: Step| s.normals()[0] * side;
        match (before.map(normal), after.map(normal)) {
            (Some(n), Some(m)) => Some((n + m) * (1.0 / (1.0 + n.dot(m)))),
            (one, None) | (None, one) => one,
        }
    }

    /// The loss of run `i` on `side` beside the runs that meet it in `now`; `None` where it lasts.
    fn loss(now: &[OffsetRun], i: usize, side: f64) -> Option<Loss> {
        let lasts = |r: &OffsetRun| r.bends || r.fixed != [false; 2] || r.into.is_some();
        let run = now.get(i).filter(|r| !lasts(r))?;
        let line = run.first?;
        let [before, after] = run.beside;
        let before = match before {
            Some(j) => Some(now.get(j)?.last?),
            None => None,
        };
        let after = match after {
            Some(j) => Some(now.get(j)?.first?),
            None => None,
        };
        let t = line.ways[0];
        let [(start, from), (end, to)] = run.passes;
        let start_moves = Self::shift(before, Some(line), side)?;
        let end_moves = Self::shift(Some(line), after, side)?;
        // It is (end - start) . t long, less what its two ends come nearer: the sum of the
        // tangents of half its turns for each unit of the level.
        let nearer = start_moves.dot(t) - end_moves.dot(t);
        let level =
            ((end - start).dot(t) + start_moves.dot(t) * from - end_moves.dot(t) * to) / nearer;
        (nearer > 0.0 && level.is_finite()).then(|| Loss {
            level,
            meeting: start + start_moves * (level - from),
        })
    }

    /// Run `i`, lost next on `side`, with the runs beside it lost in the same place.
    fn lost_together(now: &[OffsetRun], i: usize, side: f64) -> Option<LostTogether> {
        let meeting = Self::loss(now, i, side)?.meeting;
        let mut runs = vec![i];
        let mut beside = [None; 2];
        for (end, last) in beside.iter_mut().enumerate() {
            let mut at = *now.get(i)?.beside.get(end)?;
            // (round a closed path it may come back to where it set out)
            while let Some(j) = at.filter(|j| *j != i) {
                let here =
                    Self::loss(now, j, side).is_some_and(|l| l.meeting.dist(meeting) <= FLAT);
                if !here {
                    break;
                }
                runs.push(j);
                at = *now.get(j)?.beside.get(end)?;
            }
            *last = at;
        }
        let mut lost = LostTogether {
            runs,
            meeting,
            beside: None,
            opposite: false,
        };
        let [Some(before), Some(after)] = beside else {
            return Some(lost);
        };
        // Three runs round a closed path have no fourth to go on with.
        if before == i || before == after || now.get(before)?.beside[0] == Some(after) {
            return Some(lost);
        }
        let (mut whole, mut toward, mut away) = (0.0_f64, false, false);
        let mut at = before;
        while at != after {
            let run = now.get(at)?;
            let next = run.beside[1]?;
            let (a, b) = (run.last?.ways[0], now.get(next)?.first?.ways[0]);
            let turn = crate::det::atan2(a.cross(b), a.dot(b)) * side;
            whole += turn;
            toward |= turn > 0.0;
            away |= turn < 0.0;
            lost.opposite |= run.opposite;
            at = next;
        }
        lost.opposite |= toward && away;
        let goes_on = whole.abs() < std::f64::consts::PI - SMOOTH;
        lost.beside = goes_on.then_some([before, after]);
        Some(lost)
    }

    /// Where the runs `before` and `after` meet at `level` on `side`, from the point `from` of
    /// their mitre on.
    fn meet_at(before: Step, after: Step, from: Vec2, side: f64, level: f64) -> Option<Vec2> {
        let toward = |s: Step| Step { left: side, ..s };
        let (a, b) = (before.ways[0], after.ways[0]);
        let at = if a.cross(b).abs() < NEARLY_IN_LINE && a.dot(b) > 0.0 {
            let on = level - side * before.level(from);
            Some(from + Self::shift(Some(before), Some(after), side)? * on)
        } else {
            both_at(&toward(before), &toward(after), level)
                .first()
                .copied()
        };
        at.filter(|p| p.is_finite())
    }

    /// Fixes the end the runs `p` and `q` share from the point `from` on where it leaves the line of
    /// one of them that bends before the level `reach` on `side`. Both runs' cuts are left alone
    /// then, since each asks this of both.
    fn keep_on_lines(now: &mut [OffsetRun], [p, q]: [usize; 2], from: Vec2, side: f64, reach: f64) {
        let (Some(before), Some(after)) = (now.get(p).copied(), now.get(q).copied()) else {
            return;
        };
        if !before.bends && !after.bends {
            return;
        }
        let far = before
            .last
            .zip(after.first)
            .and_then(|(a, b)| Self::meet_at(a, b, from, side, reach));
        // (it moves straight from the one point to the other)
        let stays = |run: &OffsetRun, end: usize| {
            far.is_some_and(|far| run.stays_on_line(end, from) && run.stays_on_line(end, far))
        };
        if let Some(run) = now.get_mut(p) {
            run.fixed[1] |= !stays(&before, 1);
        }
        if let Some(run) = now.get_mut(q) {
            run.fixed[0] |= !stays(&after, 0);
        }
    }

    /// The losses at this end of the run on `side` before the level `inner`: where each starts to
    /// count and the run it meets from there on. Empty where the run itself is lost but no run
    /// beside this end of it was before; `None` where nothing changes ([`LostRuns`]). The cuts
    /// go on to the level `reach`.
    fn losses(&self, side: f64, inner: f64, reach: f64) -> Option<Vec<(Vec2, usize)>> {
        let mut runs = self.runs.clone();
        for (p, run) in self.runs.iter().enumerate() {
            if let Some(q) = run.beside[1] {
                Self::keep_on_lines(&mut runs, [p, q], run.passes[1].0, side, reach);
            }
        }
        let mut due = BTreeSet::new();
        let mut level = 0.0_f64;
        let mut changes: Vec<(Vec2, usize)> = Vec::new();
        let mut moved: Vec<usize> = (0..runs.len()).collect();
        loop {
            for i in moved {
                let next = Self::loss(&runs, i, side).map(|l| l.level.max(level).to_bits());
                let Some(run) = runs.get_mut(i) else { continue };
                if let Some(old) = run.due {
                    due.remove(&(old, i));
                }
                run.due = next;
                due.extend(next.map(|bits| (bits, i)));
            }
            // (the bits of positive numbers are in the numbers' order)
            let Some((bits, i)) = due.pop_first() else {
                break;
            };
            level = f64::from_bits(bits);
            if inner <= level {
                break;
            }
            let lost = Self::lost_together(&runs, i, side)?;
            for j in &lost.runs {
                let run = runs.get_mut(*j)?;
                if let Some(old) = run.due.take() {
                    due.remove(&(old, *j));
                }
                match lost.beside {
                    Some([p, _]) => run.into = Some(p),
                    None => run.fixed = [true; 2],
                }
            }
            let Some([p, q]) = lost.beside else {
                moved = Vec::new();
                continue;
            };
            let before = runs.get_mut(p)?;
            before.beside[1] = Some(q);
            before.passes[1] = (lost.meeting, level);
            before.opposite |= lost.opposite;
            let after = runs.get_mut(q)?;
            after.beside[0] = Some(p);
            after.passes[0] = (lost.meeting, level);
            Self::keep_on_lines(&mut runs, [p, q], lost.meeting, side, reach);
            let met = match self.side {
                CornerSide::Before => (p == self.kept).then_some(q),
                CornerSide::After => (q == self.kept).then_some(p),
            };
            if let Some(met) = met {
                match changes.last_mut() {
                    // Two losses in one place are one.
                    Some((at, run)) if at.dist(lost.meeting) <= FLAT => *run = met,
                    _ => changes.push((lost.meeting, met)),
                }
            }
            moved = vec![p, q];
        }
        // The two runs that last on either side of this corner and of all that was lost there.
        let mut before = match self.side {
            CornerSide::Before => self.kept,
            CornerSide::After => self.past,
        };
        while let Some(into) = runs.get(before)?.into {
            before = into;
        }
        let before = runs.get(before)?;
        let after = runs.get(before.beside[1]?)?;
        (before.opposite && !before.fixed[1] && !after.fixed[0]).then_some(changes)
    }

    /// Where the run ends at `level` on `side` where it meets the run `other`, from the point
    /// `from` of their mitre on.
    fn mitre_at(&self, other: usize, from: Vec2, side: f64, level: f64) -> Option<Vec2> {
        let other = self.runs.get(other)?;
        let (before, after) = match self.side {
            CornerSide::Before => (self.line, other.first?),
            CornerSide::After => (other.last?, self.line),
        };
        Self::meet_at(before, after, from, side, level)
    }

    /// The two sides of the path, 1 for the left and -1 for the right, each with how far `section`
    /// reaches there and how far the cuts do.
    fn reaches(section: &SectionReach) -> impl Iterator<Item = (f64, f64, f64)> {
        let SectionReach {
            inner,
            outer,
            up,
            down,
        } = *section;
        let finite = [inner, outer, up, down].iter().all(|x| x.is_finite());
        [(1.0, inner, outer), (-1.0, outer, inner)]
            .into_iter()
            .filter(move |(_, inner, _)| finite && *inner > 0.0)
            .map(|(side, inner, outer)| {
                let spare = 0.05 * (inner + outer.max(0.0)) + 1e-3;
                (side, inner, inner + spare)
            })
    }

    /// The changes to the cutter on the plane halving the corner, to be made in this order: past
    /// each loss the run's end goes on along the plane it shares with the run it meets then.
    /// They change the cutter rather than the body, so the profile still decides where material
    /// lies. Empty where that plane holds for the whole section, and where the cut is not known.
    #[must_use]
    pub fn adjustments(&self, section: &SectionReach) -> Vec<MitreAdjustment> {
        Self::reaches(section)
            .filter_map(|(side, inner, reach)| {
                let changes = self.losses(side, inner, reach)?;
                let mut old = self.mitre_at(self.past, self.corner, side, reach)?;
                let mut out = Vec::new();
                for (meeting, other) in changes {
                    let new = self.mitre_at(other, meeting, side, reach)?;
                    // (what was lost may have turned the path by nothing on the whole)
                    if old.dist(new) > FLAT {
                        out.push(self.adjustment([meeting, old, new], section));
                    }
                    old = new;
                }
                Some(out)
            })
            .flatten()
            .collect()
    }

    /// The change from the plane through `meeting` and `old` to the one through `meeting` and
    /// `new`.
    fn adjustment(&self, triangle: [Vec2; 3], section: &SectionReach) -> MitreAdjustment {
        let [_, old, new] = triangle;
        let (up, down) = (section.up, section.down);
        let axis = self.axis();
        let pad = 0.05 * (up + down).max(0.0) + 1e-3;
        let prism = MitreCut {
            plane: Plane {
                origin: self.frame.origin - axis * (down + pad),
                ..self.frame
            },
            outline: Loop2::polygon(&triangle).ccw(),
            direction: axis,
            height: up + down + 2.0 * pad,
            near_plane: false,
        };
        let on = (new - old).dot(self.line.ways[0]);
        let extends = match self.side {
            CornerSide::Before => on > 0.0,
            CornerSide::After => on < 0.0,
        };
        if extends {
            MitreAdjustment::Remove(prism)
        } else {
            MitreAdjustment::Add(prism)
        }
    }

    /// Whether this end of the run comes past the point `at` of the run at some level of `section`,
    /// beside losses that change a cut here: a run swept in two parts from such a point would keep
    /// material there that belongs to neither side of it.
    #[must_use]
    pub fn passes(&self, at: Vec3, section: &SectionReach) -> bool {
        let at = self.frame.to_local(at);
        Self::reaches(section).any(|(side, inner, reach)| {
            let Some(changes) = self.losses(side, inner, reach) else {
                return false;
            };
            // It moves straight from each loss to the next.
            let (from, last) = changes.last().copied().unwrap_or((self.corner, self.past));
            changes
                .iter()
                .map(|(meeting, _)| *meeting)
                .chain(self.mitre_at(last, from, side, inner))
                .any(|p| {
                    let on = (p - at).dot(self.line.ways[0]);
                    match self.side {
                        CornerSide::Before => on < -FLAT,
                        CornerSide::After => on > FLAT,
                    }
                })
        })
    }
}

impl PathCorner {
    /// The corner between `before`, the smooth run of the path into it, and `after`, the one out
    /// of it. `None` where a side does not start at the corner with a line or an arc in the plane
    /// of the two directions there, and where the path does not turn or turns right back.
    #[must_use]
    pub fn new(before: &[PathSpan], after: &[PathSpan]) -> Option<PathCorner> {
        let (last, first) = (before.last()?, after.first()?);
        let (_, into) = last.tangents()?;
        let (out, _) = first.tangents()?;
        let axis = into.cross(out).normalized()?;
        if into.cross(out).len() < SMOOTH {
            return None;
        }
        let frame = Plane {
            origin: first.start(),
            x: into,
            y: axis.cross(into),
        };
        // The path turns to the left about the axis, so its inside is on the left of the way out
        // and on the right going back along the way in.
        let (back, back_whole) = steps(
            before
                .iter()
                .rev()
                .map(|s| on_plane(s, &frame, axis).map(|s| s.reversed())),
            -1.0,
        );
        let (on, on_whole) = steps(after.iter().map(|s| on_plane(s, &frame, axis)), 1.0);
        (!back.is_empty() && !on.is_empty()).then_some(PathCorner {
            frame,
            axis,
            sides: [back, on],
            whole: [back_whole, on_whole],
            past: [0.0; 2],
        })
    }

    /// The corner with the section carried straight on past the far ends of the side before it and
    /// the one after it by `past`: as far as the next mitres there take, 0 where the path ends.
    #[must_use]
    pub fn carried_on(self, past: [f64; 2]) -> PathCorner {
        PathCorner { past, ..self }
    }

    /// The corner.
    #[must_use]
    pub fn at(&self) -> Vec3 {
        self.frame.origin
    }

    /// The unit axis the path turns about at the corner, by the right hand.
    #[must_use]
    pub fn axis(&self) -> Vec3 {
        self.axis
    }

    /// The unit direction square to the path at the corner toward the corner's inside, on `side`.
    #[must_use]
    pub fn inward(&self, side: CornerSide) -> Vec3 {
        let n = self.normal(side);
        self.frame.x * n.x + self.frame.y * n.y
    }

    /// Whether `section` stands square to the path at the corner, on `side`: only then does each
    /// of its points keep one distance along lines and arcs alike.
    #[must_use]
    pub fn is_square(&self, section: &Plane, side: CornerSide) -> bool {
        let way = self.inward(side).cross(self.axis);
        section
            .x
            .cross(section.y)
            .normalized()
            .is_some_and(|n| n.cross(way).len() <= SMOOTH)
            && section.height(self.at()).abs() <= FLAT
    }

    fn steps(&self, side: CornerSide) -> &[Step] {
        let [before, after] = &self.sides;
        match side {
            CornerSide::Before => before,
            CornerSide::After => after,
        }
    }

    fn normal(&self, side: CornerSide) -> Vec2 {
        self.steps(side)
            .first()
            .map_or(Vec2::ZERO, |s| s.normals()[0])
    }

    /// Where the path along `side` turns back toward the plane halving the corner while part of
    /// the section, square to the path at the corner and carried along `side`, is still behind
    /// that plane, on the other run's side of it: the point of the path there. That part never
    /// comes past the plane, so a cut on the plane cannot part the walls behind it at the corner
    /// from those further on, which are behind it too: the plane is no mitre there.
    ///
    /// A point of the section keeps its level (how far in from the path it is, from
    /// `-section.outer` to `section.inner`), so along a line it moves with the path, and round an
    /// arc it turns with it about the arc's centre, on a circle of the arc's radius less its level
    /// where the centre is inside. So its distance past the plane grows exactly while the path's
    /// does, and is greatest where the path turns back. The section is wholly past the plane there
    /// if its two outermost levels are, by more than `FLAT`: a point nearer the plane than that is
    /// on it. A line turns back at once if it runs no farther from the plane; an arc, where its
    /// radius points square away from the plane.
    ///
    /// `None` where the section is wholly past the plane before the path turns back, where the
    /// side ends first ([`PathCorner::ends_behind`]), where a segment is not known (no line or arc
    /// in the corner's plane) and where the section reaches an arc's centre (or comes within
    /// `FLAT` of it).
    #[must_use]
    pub fn turns_back(&self, side: CornerSide, section: &SectionReach) -> Option<Vec3> {
        match self.left_behind(side, section)? {
            Behind::TurnsBack(p) => Some(p),
            Behind::Ends(_) => None,
        }
    }

    /// Where `side` ends, with the whole of it known (lines and arcs in the corner's plane), while
    /// part of the section, square to the path at the corner and carried along it, is still
    /// behind the plane halving the corner: the point of the path there. Along the whole side that
    /// part of the walls lies behind the plane; where the side ends the path, a cut on the plane
    /// leaves it out from the corner to the end. `None` where the section is wholly past the plane
    /// first, where the path turns back first ([`PathCorner::turns_back`]), where a segment is not
    /// known and where the section reaches an arc's centre; where the side ends with the section
    /// past or on the plane (within `FLAT`), as a point on it there has walls that end on the
    /// plane, where those of the other side do; and where none of the section is past the plane
    /// by then either: the plane never crosses that side's walls, and no cut on it truncates them.
    #[must_use]
    pub fn ends_behind(&self, side: CornerSide, section: &SectionReach) -> Option<Vec3> {
        match self.left_behind(side, section)? {
            Behind::Ends(p) => Some(p),
            Behind::TurnsBack(_) => None,
        }
    }

    /// Where part of the section is left behind the plane halving the corner along `side`: where
    /// the path turns back toward it, or where the side ends ([`PathCorner::turns_back`],
    /// [`PathCorner::ends_behind`]).
    fn left_behind(&self, side: CornerSide, section: &SectionReach) -> Option<Behind> {
        // The normal of the plane halving the corner, toward this side's run.
        let out = self.steps(CornerSide::After).first()?.ways[0];
        let across = (Vec2::new(1.0, 0.0) + out).normalized()?;
        let toward = match side {
            CornerSide::Before => across * -1.0,
            CornerSide::After => across,
        };
        let levels = [section.inner, -section.outer];
        if !levels.iter().all(|l| l.is_finite()) {
            return None;
        }
        let past = |p: Vec2| p.dot(toward) > FLAT;
        let behind = |p: Vec2| p.dot(toward) < -FLAT;
        let behind_at = |p: Vec2| Some(Behind::TurnsBack(self.frame.to_world(p)));
        // Whether the plane crosses the section where the last step ends: part of it past the
        // plane and part behind it, off it either way.
        let mut left_at_end = true;
        for step in self.steps(side) {
            let away = step.ways[0].dot(toward) > 0.0;
            match step.round {
                None => {
                    let n = step.normals()[0];
                    let wholly_past = |p: Vec2| levels.iter().all(|l| past(p + n * *l));
                    if !away {
                        return if wholly_past(step.from) {
                            None
                        } else {
                            behind_at(step.from)
                        };
                    }
                    if wholly_past(step.to) {
                        return None;
                    }
                    let at_end = levels.map(|l| step.to + n * l);
                    left_at_end =
                        at_end.iter().any(|p| behind(*p)) && at_end.iter().any(|p| past(*p));
                }
                Some(r) => {
                    let radii = levels.map(|l| r.radius - r.toward * l);
                    if radii.iter().any(|q| *q <= FLAT) {
                        return None;
                    }
                    let wholly_past = |angle: f64| {
                        let spoke = Vec2::from_angle(angle);
                        radii.iter().all(|q| past(r.center + spoke * *q))
                    };
                    if !away {
                        return if wholly_past(r.start) {
                            None
                        } else {
                            behind_at(step.from)
                        };
                    }
                    // Going away, the radius turns toward `toward` and points along it less
                    // than half a turn on.
                    let sense = if r.turn < 0.0 { -1.0 } else { 1.0 };
                    let on = ((toward.angle() - r.start) * sense).rem_euclid(std::f64::consts::TAU);
                    if on < r.turn.abs() {
                        let back = r.start + on * sense;
                        return if wholly_past(back) {
                            None
                        } else {
                            behind_at(r.center + Vec2::from_angle(back) * r.radius)
                        };
                    }
                    if wholly_past(r.start + r.turn) {
                        return None;
                    }
                    let spoke = Vec2::from_angle(r.start + r.turn);
                    let at_end = radii.map(|q| r.center + spoke * q);
                    left_at_end =
                        at_end.iter().any(|p| behind(*p)) && at_end.iter().any(|p| past(*p));
                }
            }
        }
        let whole = match side {
            CornerSide::Before => self.whole[0],
            CornerSide::After => self.whole[1],
        };
        let end = self.steps(side).last()?.to;
        (whole && left_at_end).then(|| Behind::Ends(self.frame.to_world(end)))
    }

    /// What the mitre takes from the sweep of a section along `side`, carried straight on past the
    /// corner by `lead`: everything nearer to the other side. `None` where the mitre is the plane
    /// halving the corner over the whole section, and where it is not known (a side leaves the
    /// lines and arcs of the corner's plane, or the section reaches an arc's centre).
    #[must_use]
    pub fn cut(&self, side: CornerSide, section: &SectionReach, lead: f64) -> Option<MitreCut> {
        let SectionReach {
            inner,
            outer,
            up,
            down,
        } = *section;
        let finite = [inner, outer, up, down, lead].iter().all(|x| x.is_finite());
        if !finite || inner <= FLAT {
            return None;
        }
        let outer = outer.max(0.0);
        let spare = 0.05 * (inner + outer) + 1e-3;
        let mitre = self.mitre(inner, inner + spare)?;
        let halving =
            (self.normal(CornerSide::Before) + self.normal(CornerSide::After)).normalized()?;
        let off = mitre
            .pieces
            .iter()
            .flat_map(|s| match *s {
                Seg2::Conic { a, apex, b, .. } => [a, apex, b],
                _ => [s.start(), s.mid(), s.end()],
            })
            .map(|p| halving.cross(p).abs())
            .fold(0.0, f64::max);
        if off <= FLAT {
            return None;
        }
        let normal = self.normal(side);
        let [before, after] = &mitre.sides;
        let (steps, foot) = match side {
            CornerSide::Before => (before, mitre.feet[0]),
            CornerSide::After => (after, mitre.feet[1]),
        };
        let (cos, sin) = (halving.dot(normal), halving.cross(normal).abs());
        // How far behind the corner the section carried on past it is taken away: no farther than
        // it is carried, since the other end of the same run may stand close behind a short side.
        let behind = 1.05 * lead.max(outer * sin / cos) + 1e-3;
        let outer = (outer + spare).min(behind * cos / sin);
        let start = halving * (-outer / cos);
        // From outside the corner in along the mitre ...
        let mut segs = vec![Seg2::Line {
            a: start,
            b: Vec2::ZERO,
        }];
        segs.extend(mitre.pieces);
        // ... square to this side past what the section reaches ...
        let last = steps.get(foot)?;
        let far = mitre.end + last.inward(mitre.end)? * (mitre.reach - mitre.level);
        segs.push(Seg2::Line {
            a: mitre.end,
            b: far,
        });
        // ... back beside the path to the corner ...
        for (i, step) in steps.iter().enumerate().take(foot + 1).rev() {
            let along = if i == foot {
                step.along(mitre.end).min(step.length)
            } else {
                step.length
            };
            segs.push(step.moved_back(mitre.reach, along));
        }
        // ... and round the end of the section carried on past it.
        let on = steps.first()?.ways[0] * -behind;
        let (inside, outside) = (normal * mitre.reach, normal * -outer);
        segs.extend([
            Seg2::Line {
                a: inside,
                b: inside + on,
            },
            Seg2::Line {
                a: inside + on,
                b: outside + on,
            },
            Seg2::Line {
                a: outside + on,
                b: start,
            },
        ]);
        segs.retain(|s| s.length() > NO_LENGTH);
        let pad = 0.05 * (up + down).max(0.0) + 1e-3;
        Some(MitreCut {
            plane: Plane {
                origin: self.at() + self.axis * -(down + pad),
                ..self.frame
            },
            outline: Loop2 { segs }.ccw(),
            direction: self.axis,
            height: up + down + 2.0 * pad,
            near_plane: off <= NEAR_PLANE.0.min(NEAR_PLANE.1 * inner),
        })
    }

    /// The mitre on the inside of the corner for a section reaching `inner`, followed to `reach`
    /// (or as near it as an arc's centre lets it).
    fn mitre(&self, inner: f64, reach: f64) -> Option<Mitre> {
        let on = self.followed(inner, reach, self.past.map(|p| p.max(GOES_ON * inner)))?;
        if on.short {
            // Beside sides nearly parallel it would run on where there is no run to cut.
            return self.followed(inner, reach, self.past);
        }
        Some(on)
    }

    /// [`PathCorner::mitre`], each side going straight on past its end by `past`.
    fn followed(&self, inner: f64, mut reach: f64, past: [f64; 2]) -> Option<Mitre> {
        let mut sides = self.sides.clone();
        for ((side, whole), past) in sides.iter_mut().zip(self.whole).zip(past) {
            if whole && past > NO_LENGTH {
                side.extend(side.last().map(|s| s.beyond(past)));
            }
        }
        let [before, after] = &sides;
        let (mut i, mut j) = (0, 0);
        let (mut p, mut level) = (Vec2::ZERO, 0.0);
        let mut pieces = Vec::new();
        for _ in 0..before.len() + after.len() {
            // (none left: a side that goes on in a way not known here)
            let (a, b) = (before.get(i)?, after.get(j)?);
            for r in [a, b].iter().filter_map(|s| s.round) {
                if r.toward > 0.0 {
                    if r.radius <= inner + FLAT {
                        return None;
                    }
                    reach = reach.min(0.5 * (inner + r.radius));
                }
            }
            // Where this pair's piece may end: over the end of either segment, at the reach, or
            // where the feet stand opposite; the last two end the mitre for good.
            let mut ends: Vec<(Vec2, f64, bool)> = [(a, b), (b, a)]
                .into_iter()
                .map(|(s, o)| {
                    let level = s.level_over_end(o);
                    let q = s.to + s.normals()[1] * level;
                    let opposed = o
                        .inward(q)
                        .is_some_and(|n| (n + s.normals()[1]).len() <= OPPOSED);
                    (q, level, opposed)
                })
                .collect();
            ends.extend(both_at(a, b, reach).into_iter().map(|q| (q, reach, true)));
            ends.extend(opposite(a, b).into_iter().map(|(q, l)| (q, l, true)));
            let slack = 1e-9 * (1.0 + a.length.min(b.length) + reach);
            let (from_a, from_b) = (a.along(p), b.along(p));
            ends.retain(|(q, l, _)| {
                let (on_a, on_b) = (a.along(*q), b.along(*q));
                q.is_finite()
                    && *l > level - slack
                    && *l <= reach + slack
                    && (a.level(*q) - l).abs() <= slack
                    && (b.level(*q) - l).abs() <= slack
                    && on_a >= from_a - slack
                    && on_a <= a.length + slack
                    && on_b >= from_b - slack
                    && on_b <= b.length + slack
            });
            // The first of them the mitre comes to, going away from the corner on both sides; of
            // those in one place, one it ends at for good.
            let gone = |e: &(Vec2, f64, bool)| a.along(e.0) + b.along(e.0);
            let first = *ends.iter().min_by(|x, y| gone(x).total_cmp(&gone(y)))?;
            let near = gone(&first) + 4.0 * slack;
            let (q, l, last) = *ends
                .iter()
                .find(|e| e.2 && gone(e) <= near)
                .unwrap_or(&first);
            if p.dist(q) > NO_LENGTH {
                pieces.push(mitre_piece(a, b, p, q)?);
            }
            (p, level) = (q, l);
            let feet = [i, j];
            if a.along(q) >= a.length - slack {
                i += 1;
            }
            if b.along(q) >= b.length - slack {
                j += 1;
            }
            let out = last || level > inner + slack;
            let ended = (i == before.len() && self.whole[0]) || (j == after.len() && self.whole[1]);
            if out || ended {
                return Some(Mitre {
                    short: !out,
                    pieces,
                    end: p,
                    level,
                    feet,
                    reach: reach.max(level),
                    sides,
                });
            }
        }
        None
    }
}

/// `spans`, which follow each other, as the one line they are drawn along; `None` where one of them
/// is no line, leaves that line or runs back on it.
#[must_use]
pub fn one_line(spans: &[PathSpan]) -> Option<PathSpan> {
    let (a, b) = (spans.first()?.start(), spans.last()?.end());
    let along = (b - a).normalized()?;
    let on_it = |span: &PathSpan| match *span {
        PathSpan::Line { a: from, b: to } => {
            along.cross(to - a).len() <= NO_LENGTH && along.dot(to - from) > 0.0
        }
        _ => false,
    };
    spans.iter().all(on_it).then_some(PathSpan::Line { a, b })
}

/// The first segment of `spans` (`end` 0) or the last (`end` 1), with those next to it that are
/// drawn along the same line ([`one_line`]).
fn line_at_end(spans: &[PathSpan], end: usize) -> Option<PathSpan> {
    let is_line = |span: &&PathSpan| matches!(span, PathSpan::Line { .. });
    let lines = if end == 0 {
        spans.iter().take_while(is_line).count()
    } else {
        spans.iter().rev().take_while(is_line).count()
    };
    let joined = (2..=lines).rev().find_map(|n| {
        one_line(if end == 0 {
            spans.get(..n)?
        } else {
            spans.get(spans.len().checked_sub(n)?..)?
        })
    });
    let outer = if end == 0 {
        spans.first()
    } else {
        spans.last()
    };
    joined.or_else(|| outer.copied())
}

/// Whether `line` is a straight run through `at` that a path coming from `before` turns into at a
/// corner: `false` where `at` lies beside it, or where `before` runs on into it (within 1e-3 rad).
#[must_use]
pub fn turns_into(before: &PathSpan, line: &PathSpan, at: Vec3) -> bool {
    let PathSpan::Line { a, b } = *line else {
        return false;
    };
    let (Some(along), Some((_, coming))) = ((b - a).normalized(), before.tangents()) else {
        return false;
    };
    along.cross(at - a).len() <= NO_LENGTH && coming.dot(along) < crate::det::cos(1e-3)
}

/// `span` on the plane of `frame`, whose unit normal is `axis`; `None` where it is no line or arc
/// in that plane.
fn on_plane(span: &PathSpan, frame: &Plane, axis: Vec3) -> Option<Seg2> {
    let flat = |p: Vec3| frame.height(p).abs() <= SMOOTH * 1e-2 * (1.0 + p.dist(frame.origin));
    match *span {
        PathSpan::Line { a, b } => (flat(a) && flat(b)).then(|| Seg2::Line {
            a: frame.to_local(a),
            b: frame.to_local(b),
        }),
        PathSpan::Arc {
            a,
            center,
            axis: k,
            angle,
        } => {
            let k = k.normalized()?;
            let spoke = frame.to_local(a) - frame.to_local(center);
            (flat(a) && flat(center) && k.cross(axis).len() <= SMOOTH * 1e-2).then(|| Seg2::Arc {
                center: frame.to_local(center),
                radius: spoke.len(),
                start: spoke.angle(),
                sweep: if k.dot(axis) < 0.0 { -angle } else { angle },
            })
        }
        PathSpan::Curve {
            plane,
            seg: seg @ (Seg2::Line { .. } | Seg2::Arc { .. }),
        } => on_plane(&PathSpan::of_sketch(&plane, &seg), frame, axis),
        PathSpan::Curve { .. } | PathSpan::Bezier(_) => None,
    }
}

/// The segments of one side of a corner from it away, as far as each is known and carries on
/// smoothly from the one before it, and whether that is all of them.
fn steps(segs: impl Iterator<Item = Option<Seg2>>, left: f64) -> (Vec<Step>, bool) {
    let mut out: Vec<Step> = Vec::new();
    for seg in segs {
        let Some(step) = seg.and_then(|s| Step::new(&s, left)) else {
            return (out, false);
        };
        if out.last().is_some_and(|l| {
            l.to.dist(step.from) > FLAT || l.ways[1].cross(step.ways[0]).abs() > SMOOTH
        }) {
            return (out, false);
        }
        out.push(step);
    }
    (out, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, PI};

    fn at(x: f64, y: f64) -> Vec3 {
        Vec3::new(x, y, 0.0)
    }

    fn line(a: [f64; 2], b: [f64; 2]) -> PathSpan {
        PathSpan::Line {
            a: at(a[0], a[1]),
            b: at(b[0], b[1]),
        }
    }

    fn arc(a: [f64; 2], c: [f64; 2], angle: f64) -> PathSpan {
        PathSpan::Arc {
            a: at(a[0], a[1]),
            center: at(c[0], c[1]),
            axis: Vec3::Z,
            angle,
        }
    }

    fn reach(inner: f64, outer: f64) -> SectionReach {
        SectionReach {
            inner,
            outer,
            up: 2.0,
            down: 0.0,
        }
    }

    fn far(x: f64, y: f64) -> f64 {
        Vec2::new(x, y).len()
    }

    /// Runs 3 and 4 of this path are gone 29.1717 inward and run 2 disappears at 29.7315 (its length
    /// there, from its two half angles, is 24.5969 - 0.8273 d). A section that ends before that is
    /// carried along runs 1, 2 and 5; one that reaches further is not.
    #[test]
    fn a_run_that_disappears_within_the_section_keeps_the_path() {
        let plane = Plane {
            origin: Vec3::ZERO,
            x: Vec3::Y,
            y: Vec3::Z,
        };
        let path = [
            line([0.0, 0.0], [86.173, 0.0]),
            line([86.173, 0.0], [109.5397, -7.6815]),
            line([109.5397, -7.6815], [115.7723, -13.8328]),
            line([115.7723, -13.8328], [116.0042, -35.7935]),
            line([116.0042, -35.7935], [62.5072, -95.0043]),
        ];
        let runs = |far: f64| {
            let section = Loop2::polygon(&[
                Vec2::new(-far, 0.0),
                Vec2::new(-29.1717, 0.0),
                Vec2::new(-29.1717, 12.95),
                Vec2::new(-far, 12.95),
            ]);
            inset_past_consumed_runs(&path, &plane, &section.segs).map(|path| path.len())
        };
        assert_eq!(runs(29.72), Some(3));
        assert_eq!(runs(29.74), None);
        assert_eq!(runs(44.3573), None);
    }

    #[test]
    fn an_inset_chain_joins_the_neighbours_of_consumed_runs() {
        let plane = Plane {
            origin: Vec3::ZERO,
            x: Vec3::Y,
            y: Vec3::Z,
        };
        let path = [
            line([0.0, 0.0], [30.0, 0.0]),
            line([30.0, 0.0], [33.0, 4.0]),
            line([33.0, 4.0], [33.0, 34.0]),
        ];
        let section = |lo: f64| {
            Loop2::polygon(&[
                Vec2::new(lo, 0.0),
                Vec2::new(10.0, 0.0),
                Vec2::new(10.0, 10.0),
                Vec2::new(lo, 10.0),
            ])
        };
        // The middle run has length 5 - 5d/6 and disappears at d = 6. At d = 7,
        // the surviving supports y = 7 and x = 26 meet at (26, 7).
        let inset = inset_past_consumed_runs(&path, &plane, &section(7.0).segs)
            .expect("the middle run is consumed");
        assert_eq!(
            inset,
            vec![
                line([0.0, 7.0], [26.0, 7.0]),
                line([26.0, 7.0], [26.0, 34.0]),
            ]
        );
        assert!(inset_past_consumed_runs(&path, &plane, &section(0.0).segs).is_none());
        assert!(inset_past_consumed_runs(&path, &plane, &section(5.0).segs).is_none());
        // Two successive disappearances, not just one special middle segment.
        let chain = [
            line([0.0, 0.0], [30.0, 0.0]),
            line([30.0, 0.0], [33.0, 1.0]),
            line([33.0, 1.0], [34.0, 4.0]),
            line([34.0, 4.0], [34.0, 34.0]),
        ];
        let inset = inset_past_consumed_runs(&chain, &plane, &section(7.0).segs)
            .expect("both middle supports are consumed");
        assert_eq!(
            inset,
            vec![
                line([0.0, 7.0], [27.0, 7.0]),
                line([27.0, 7.0], [27.0, 34.0]),
            ]
        );
    }

    #[test]
    fn a_corner_between_lines_has_the_plane_that_halves_it() {
        let c = PathCorner::new(
            &[line([0.0, 0.0], [20.0, 0.0])],
            &[line([20.0, 0.0], [20.0, 30.0])],
        )
        .unwrap();
        for side in [CornerSide::Before, CornerSide::After] {
            assert!(c.cut(side, &reach(4.0, 1.0), 2.0).is_none(), "{side:?}");
        }
        // So has one between two arcs that mirror each other in that plane, x = 0.
        let c = PathCorner::new(
            &[arc(
                rotate([0.0, 0.0], [-6.0, -8.0], 1.0),
                [-6.0, -8.0],
                -1.0,
            )],
            &[arc([0.0, 0.0], [6.0, -8.0], -1.0)],
        )
        .unwrap();
        assert!(c.cut(CornerSide::After, &reach(4.0, 1.0), 2.0).is_none());
    }

    /// The path through `points`, one line for each run.
    fn runs(points: &[[f64; 2]], mirror: f64) -> Vec<[PathSpan; 1]> {
        let at = |p: [f64; 2]| [p[0], mirror * p[1]];
        points
            .iter()
            .zip(points.iter().skip(1))
            .map(|(a, b)| [line(at(*a), at(*b))])
            .collect()
    }

    fn end_of(runs: &[[PathSpan; 1]], kept: usize, side: CornerSide) -> Option<LostRuns> {
        let runs: Vec<&[PathSpan]> = runs.iter().map(<[_; 1]>::as_slice).collect();
        LostRuns::new(&runs, false, kept, side)
    }

    /// The section reaching `inner` to the left of the path as it is not mirrored.
    fn to_the_side(end: &LostRuns, mirror: f64, inner: f64) -> SectionReach {
        if end.axis().z * mirror > 0.0 {
            reach(inner, 0.0)
        } else {
            reach(0.0, inner)
        }
    }

    /// How far to the side of run `i` of `points` a corner of a prism lies.
    fn level_of(points: &[[f64; 2]], i: usize, mirror: f64, p: Vec3) -> f64 {
        let (a, b) = (Vec2::from(points[i]), Vec2::from(points[i + 1]));
        let n = (b - a).normalized().unwrap().perp();
        n.dot(Vec2::new(p.x, mirror * p.y) - a)
    }

    /// The path (0, 0), (40, 0), (40, 5), then 6 long at 45 degrees, then up. The second run
    /// goes at d1 = 5 / (2 - sqrt(2)) = 8.536 to the left. From there the third shortens at both
    /// ends by (sqrt(2) - 1) for each unit of d, so it goes at d1 + 3 / (sqrt(2) - 1) = 15.778.
    /// Below that the outer runs' mitre holds; past it the first and the fourth run meet.
    #[test]
    fn a_mitre_goes_on_past_a_second_lost_run() {
        let end = [40.0 + 18.0_f64.sqrt(), 5.0 + 18.0_f64.sqrt()];
        let path = [
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 5.0],
            end,
            [end[0], end[1] + 30.0],
        ];
        for mirror in [1.0, -1.0] {
            let runs = runs(&path, mirror);
            for (kept, side, counts) in [
                (0, CornerSide::Before, [0, 1, 1, 2]),
                (2, CornerSide::After, [0, 1, 1, 1]),
                (3, CornerSide::After, [0, 0, 0, 1]),
                (1, CornerSide::Before, [0; 4]),
                (2, CornerSide::Before, [0; 4]),
            ] {
                let c = end_of(&runs, kept, side).unwrap();
                let got = [8.0, 12.0, 15.7, 15.8]
                    .map(|inner| c.adjustments(&to_the_side(&c, mirror, inner)).len());
                assert_eq!(got, counts, "mirror {mirror}, run {kept}, {side:?}");
                // To the other side of the path no run is lost.
                assert!(
                    c.adjustments(&to_the_side(&c, -mirror, 30.0)).is_empty(),
                    "mirror {mirror}, run {kept}, {side:?}"
                );
            }
        }
    }

    #[test]
    fn opposite_mitres_continue_between_the_surviving_offset_lines() {
        // Offset corners: (40-d,d), (40-d,5+(sqrt(2)-1)*d).
        // They meet at d=5/(2-sqrt(2)). Beyond that event the outer lines
        // y=d and y=x-35+sqrt(2)*d meet at (35+(1-sqrt(2))*d,d).
        let level = 5.0 / (2.0 - 2.0_f64.sqrt());
        let path = [[0.0, 0.0], [40.0, 0.0], [40.0, 5.0], [70.0, 35.0]];
        for mirror in [1.0, -1.0] {
            let runs = runs(&path, mirror);
            for (kept, side) in [(0, CornerSide::Before), (2, CornerSide::After)] {
                let c = end_of(&runs, kept, side).unwrap();
                assert!(
                    c.adjustments(&to_the_side(&c, mirror, 8.0)).is_empty(),
                    "{mirror}: {side:?}"
                );
                let changes = c.adjustments(&to_the_side(&c, mirror, 20.0));
                let ((CornerSide::Before, [MitreAdjustment::Remove(relief)])
                | (CornerSide::After, [MitreAdjustment::Add(relief)])) = (side, changes.as_slice())
                else {
                    panic!("mirror {mirror}, side {side:?}: wrong cutter change {changes:?}")
                };
                // Its two rays share the exact event point. The third vertex is on
                // the virtual bisector, n0.p = n2.(p-c), not the vanished line.
                let levels = |p: Vec3| [0, 1, 2].map(|i| level_of(&path, i, mirror, p));
                let vertices: Vec<[f64; 3]> = relief
                    .outline
                    .segs
                    .iter()
                    .map(|s| levels(relief.plane.to_world(s.start())))
                    .collect();
                assert!(
                    vertices
                        .iter()
                        .any(|l| l.iter().all(|l| (l - level).abs() < 1e-12)),
                    "{mirror}: {side:?}"
                );
                assert!(
                    vertices
                        .iter()
                        .any(|[first, _, last]| (first - last).abs() < 1e-12 && *first > 20.0),
                    "{mirror}: {side:?}"
                );
            }
        }
        // Three runs that turn one way cover each other where the middle one is gone.
        let same_turn = runs(&[[0.0, 0.0], [40.0, 0.0], [40.0, 5.0], [10.0, 35.0]], 1.0);
        let c = end_of(&same_turn, 0, CornerSide::Before).unwrap();
        assert!(c.adjustments(&reach(20.0, 0.0)).is_empty());
    }

    /// Paths that lose the three runs between their first and their last one, in each order the
    /// three can go in. A run's length at the level `d` falls by tan(a/2) + tan(b/2) for each unit
    /// of `d`, `a` and `b` the turns at its ends then, and the corner left by a lost run turns by
    /// the sum of its two; the levels below follow from that by hand, one loss after another.
    ///
    /// Each end of each run is then cut on one plane after another. A change to its cutter starts
    /// at a point that lies at the level of the loss from three runs: its own, the lost one and
    /// the one it meets from there on. The change's other two corners lie past the section, one as
    /// far from the run as from the lost one and one as far as from the next.
    #[test]
    fn each_end_goes_from_plane_to_plane_as_three_runs_are_lost() {
        type Row = ([[f64; 2]; 6], [usize; 3], [f64; 3]);
        #[rustfmt::skip]
        let rows: [Row; 6] = [
            ([[0.0, 0.0], [30.0, 0.0], [33.0, -1.0], [31.0, 3.0], [31.0, 9.0], [42.0, 40.0]], [1, 2, 3], [1.404249, 2.427051, 10.871676]),
            ([[0.0, 0.0], [30.0, 0.0], [29.0, -4.0], [35.0, 1.0], [36.0, 1.0], [54.0, 35.0]], [1, 3, 2], [2.313087, 4.166120, 6.959871]),
            ([[0.0, 0.0], [30.0, 0.0], [36.0, 3.0], [34.0, 5.0], [35.0, 8.0], [40.0, 39.0]], [2, 1, 3], [3.676185, 4.814061, 10.516540]),
            ([[0.0, 0.0], [30.0, 0.0], [35.0, 2.0], [39.0, 1.0], [37.0, 6.0], [52.0, 36.0]], [2, 3, 1], [2.525791, 5.392889, 9.401775]),
            ([[0.0, 0.0], [30.0, 0.0], [32.0, 1.0], [35.0, 3.0], [36.0, 3.0], [42.0, 39.0]], [3, 1, 2], [1.837048, 7.495391, 9.185242]),
            ([[0.0, 0.0], [30.0, 0.0], [33.0, -2.0], [34.0, -6.0], [39.0, -9.0], [45.0, 21.0]], [3, 2, 1], [3.180718, 4.174516, 9.620699]),
        ];
        let mut wrong = Vec::new();
        for (path, order, levels) in &rows {
            for mirror in [1.0, -1.0] {
                let runs = runs(path, mirror);
                for (kept, side) in (0..5).flat_map(|i| {
                    [(i, CornerSide::Before), (i, CornerSide::After)]
                        .into_iter()
                        .filter(move |(i, side)| {
                            (*i, *side) != (0, CornerSide::After)
                                && (*i, *side) != (4, CornerSide::Before)
                        })
                }) {
                    // The runs this end meets one after another, each till it is lost.
                    let step = |i: usize, left: &[usize]| {
                        if side == CornerSide::Before {
                            left.iter().copied().find(|j| *j > i)
                        } else {
                            left.iter().copied().rev().find(|j| *j < i)
                        }
                    };
                    let mut left: Vec<usize> = (0..5).collect();
                    let mut want = Vec::new();
                    for (lost, level) in order.iter().zip(levels) {
                        let old = step(kept, &left);
                        left.retain(|i| i != lost);
                        if kept == *lost {
                            break;
                        }
                        if old == Some(*lost) {
                            want.push((*level, *lost, step(kept, &left).unwrap()));
                        }
                    }
                    let c = end_of(&runs, kept, side).unwrap();
                    let got = c.adjustments(&to_the_side(&c, mirror, 12.0));
                    let mut right = got.len() == want.len();
                    for (change, (level, old, new)) in got.iter().zip(&want) {
                        let (MitreAdjustment::Remove(prism) | MitreAdjustment::Add(prism)) = change;
                        let corners: Vec<[f64; 3]> = prism
                            .outline
                            .segs
                            .iter()
                            .map(|s| prism.plane.to_world(s.start()))
                            .map(|p| [kept, *old, *new].map(|i| level_of(path, i, mirror, p)))
                            .collect();
                        let past = 12.0 + 0.6 + 1e-3;
                        let is = |a: f64, b: f64| (a - b).abs() < 1e-6;
                        right &= corners.len() == 3
                            && corners.iter().any(|c| c.iter().all(|l| is(*l, *level)))
                            && corners.iter().any(|c| is(c[0], past) && is(c[1], past))
                            && corners.iter().any(|c| is(c[0], past) && is(c[2], past));
                    }
                    if !right {
                        wrong.push(format!(
                            "{path:?}, mirror {mirror}, run {kept}, {side:?}: want {want:?}, got {got:?}"
                        ));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Runs whose lines all pass 6 to the right of the origin are all lost there at the level 6,
    /// each of them `6 (tan(a/2) + tan(b/2))` long between its turns `a` and `b`. The two long
    /// runs beside them then go on together from the origin, on the plane halving the angle
    /// between them: they may be in line, or turn away from the side.
    ///
    /// Past the spot the run ends on that plane, so `h` further out it is `h tan(w/2)` shorter, `w`
    /// the turn on the whole, where its own corner of the turn `t` made it `h tan(t/2)` shorter.
    /// The change is the triangle between the two: `h^2 |tan(w/2) - tan(t/2)| / 2`. For 0, -50, 50
    /// and 0 degrees, `h` = 4.501, it adds 4.501^2 tan(25) / 2 = 4.7235, all of what lies behind
    /// the plane x = 0 there.
    ///
    /// Any two turns beside each other here go toward the side together, else the run between them
    /// had no length. So three runs, between four turns, never leave the path in line on the whole;
    /// two and four can.
    #[test]
    fn runs_lost_in_one_place_are_lost_together() {
        let spot = 6.0_f64;
        let inner = 10.0_f64;
        let past = inner * 1.05 + 1e-3;
        // The headings of the runs, degrees.
        let rows: [&[f64]; 6] = [
            &[0.0, -50.0, 50.0, 0.0],
            &[17.0, -33.0, 67.0, 17.0],
            &[15.0, -50.0, 50.0, -15.0],
            &[-15.0, -50.0, 50.0, 15.0],
            &[0.0, -60.0, 20.0, -30.0, 30.0],
            &[0.0, -60.0, 20.0, -30.0, 40.0, 0.0],
        ];
        let mut wrong = Vec::new();
        for headings in rows {
            let ways: Vec<Vec2> = headings
                .iter()
                .map(|h| Vec2::from_angle(h.to_radians()))
                .collect();
            let last = ways.len() - 1;
            let mut path: Vec<Vec2> = ways
                .iter()
                .zip(ways.iter().skip(1))
                .map(|(a, b)| (a.perp() + b.perp()) * (-spot / (1.0 + a.dot(*b))))
                .collect();
            path.insert(0, path[0] - ways[0] * 30.0);
            path.push(path[last] + ways[last] * 30.0);
            let path: Vec<[f64; 2]> = path.into_iter().map(<[f64; 2]>::from).collect();
            let turned = headings[last] - headings[0];
            let halving = ways[0].perp() + ways[last].perp();
            for mirror in [1.0, -1.0] {
                let runs = runs(&path, mirror);
                for (kept, side, beside, other, turn) in [
                    (0, CornerSide::Before, 1, last, headings[1] - headings[0]),
                    (
                        last,
                        CornerSide::After,
                        last - 1,
                        0,
                        headings[last] - headings[last - 1],
                    ),
                ] {
                    let c = end_of(&runs, kept, side).unwrap();
                    let before = c.adjustments(&to_the_side(&c, mirror, 5.9));
                    let got = c.adjustments(&to_the_side(&c, mirror, inner));
                    // The run ends sooner from there on where the path turns more on the whole
                    // than at its own corner.
                    let prism = match got.as_slice() {
                        [MitreAdjustment::Add(prism)] if turned > turn => prism,
                        [MitreAdjustment::Remove(prism)] if turned < turn => prism,
                        _ => {
                            wrong.push(format!("{headings:?}, {mirror}, {side:?}: {got:?}"));
                            continue;
                        }
                    };
                    let corners: Vec<Vec3> = prism
                        .outline
                        .segs
                        .iter()
                        .map(|s| prism.plane.to_world(s.start()))
                        .collect();
                    let out =
                        |i: usize, p: Vec3| (level_of(&path, i, mirror, p) - past).abs() < 1e-9;
                    let halves = |p: Vec3| halving.cross(Vec2::new(p.x, mirror * p.y)).abs() < 1e-9;
                    let old = |p: &Vec3| out(kept, *p) && out(beside, *p);
                    let new = |p: &Vec3| out(kept, *p) && out(other, *p) && halves(*p);
                    let bend = |turn: f64| crate::det::tan((0.5 * turn).to_radians());
                    let beyond = past - spot;
                    let area = 0.5 * beyond * beyond * (bend(turned) - bend(turn)).abs();
                    // (the prism starts below the path's plane, by its pad)
                    let right = before.is_empty()
                        && corners.len() == 3
                        && (prism.outline.signed_area() - area).abs() < 1e-9
                        && corners.iter().any(|p| far(p.x, p.y) < 1e-9)
                        && corners.iter().any(old)
                        && corners.iter().any(new);
                    if !right {
                        wrong.push(format!(
                            "{headings:?}, mirror {mirror}, {side:?}: {before:?}, then {got:?}"
                        ));
                    }
                }
                // Nothing is left of the ones between past the spot, so no cut of theirs changes.
                for kept in 1..last {
                    for side in [CornerSide::Before, CornerSide::After] {
                        let c = end_of(&runs, kept, side).unwrap();
                        let got = c.adjustments(&to_the_side(&c, mirror, inner));
                        if !got.is_empty() {
                            wrong.push(format!(
                                "{headings:?}, mirror {mirror}, run {kept}, {side:?}: {got:?}"
                            ));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The V of the headings -50 and 50 above with its tip cut off by a level run at y = -8. That
    /// run goes first, where it meets the V's tip: `-8 + d = -(6 - d) / cos(50)`, so at the level
    /// 2.4011. The two sides of the V then meet each other and go at the origin, at the level 6,
    /// where three runs are gone and the path turns by nothing on the whole. The outer runs are cut
    /// as beside the whole V: the plane x = 0 in place of the one at 25 degrees to it.
    #[test]
    fn three_lost_runs_may_leave_the_path_in_line() {
        let tilt = 50.0_f64.to_radians();
        let top = 6.0 * crate::det::tan(0.5 * tilt);
        let low = (6.0 / crate::det::cos(tilt) - 8.0) / crate::det::tan(tilt);
        let path = [
            [-top - 30.0, -6.0],
            [-top, -6.0],
            [-low, -8.0],
            [low, -8.0],
            [top, -6.0],
            [top + 30.0, -6.0],
        ];
        for mirror in [1.0, -1.0] {
            let runs = runs(&path, mirror);
            for (kept, side) in [(0, CornerSide::Before), (4, CornerSide::After)] {
                let c = end_of(&runs, kept, side).unwrap();
                for inner in [2.3, 2.5, 5.9] {
                    let got = c.adjustments(&to_the_side(&c, mirror, inner));
                    assert!(got.is_empty(), "{mirror}, {side:?}, {inner}: {got:?}");
                }
                let got = c.adjustments(&to_the_side(&c, mirror, 10.0));
                let [MitreAdjustment::Add(prism)] = got.as_slice() else {
                    panic!("{mirror}, {side:?}: {got:?}")
                };
                // From the origin up to the reach, 10.501 from the outer runs' line.
                let area = 0.5 * 4.501 * 4.501 * crate::det::tan(0.5 * tilt);
                assert!((prism.outline.signed_area() - area).abs() < 1e-9);
                for y in [0.0, 4.501] {
                    let here = |s: &Seg2| {
                        let p = prism.plane.to_world(s.start());
                        far(p.x, mirror * p.y - y) < 1e-9
                    };
                    let any = prism.outline.segs.iter().any(here);
                    assert!(any, "{mirror}, {side:?}: no corner at (0, {y}) in {got:?}");
                }
            }
        }
    }

    /// Where a stretch of lost runs reaches a free end of the path, or one of the runs that would
    /// be left beside it is not straight, the cut is left alone.
    #[test]
    fn lost_runs_beside_what_is_not_known_change_nothing() {
        // The last run is sqrt(2) long and 0.414 longer for each unit of d while the second one is
        // there, up to 8.536. From then on it is as much shorter: it goes at 20.485.
        let short = runs(&[[0.0, 0.0], [40.0, 0.0], [40.0, 5.0], [41.0, 6.0]], 1.0);
        let c = end_of(&short, 0, CornerSide::Before).unwrap();
        assert_eq!(c.adjustments(&reach(20.0, 0.0)).len(), 1);
        assert!(c.adjustments(&reach(21.0, 0.0)).is_empty());
        // The last run bends on after sqrt(2). At the level d its start is (0.5858 d - 10) / sqrt(2)
        // along it, 1.628 where the cuts end (d = 21.001): on the arc by then. So neither of the two
        // runs that meet there is cut in another way.
        let first = [line([0.0, 0.0], [40.0, 0.0])];
        let middle = [line([40.0, 0.0], [40.0, 5.0])];
        let bent = [
            line([40.0, 5.0], [41.0, 6.0]),
            arc([41.0, 6.0], [31.0, 16.0], 0.5),
        ];
        for (kept, side) in [(0, CornerSide::Before), (2, CornerSide::After)] {
            let c = LostRuns::new(&[&first, &middle, &bent], false, kept, side).unwrap();
            assert!(c.adjustments(&reach(20.0, 0.0)).is_empty(), "{side:?}");
        }
        // One that sets out on an arc has no line to meet the first run on.
        let round = [arc([40.0, 5.0], [30.0, 15.0], 0.5)];
        let c = LostRuns::new(&[&first, &middle, &round], false, 0, CornerSide::Before).unwrap();
        assert!(c.adjustments(&reach(20.0, 0.0)).is_empty());
    }

    /// The path (0, 0), (40, 0), (40, 5), (70, 35) with its last run going on into an arc after
    /// 21 sqrt(2), or the first one coming out of an arc at x = 10: the lost run's place is far from
    /// both, so each end is cut as beside the straight run, also where the straight part is drawn
    /// in several lines with a point close to the corner.
    #[test]
    fn a_run_that_bends_further_on_is_met_on_its_line() {
        let first = [line([0.0, 0.0], [40.0, 0.0])];
        let middle = [line([40.0, 0.0], [40.0, 5.0])];
        let last = [line([40.0, 5.0], [70.0, 35.0])];
        let out_of_arc = [
            arc([0.0, 10.0], [10.0, 10.0], FRAC_PI_2),
            line([10.0, 0.0], [40.0, 0.0]),
        ];
        let into_arc = [
            line([40.0, 5.0], [61.0, 26.0]),
            arc([61.0, 26.0], [51.0, 36.0], 0.5),
        ];
        let out_of_arc_in_lines = [
            arc([0.0, 10.0], [10.0, 10.0], FRAC_PI_2),
            line([10.0, 0.0], [38.0, 0.0]),
            line([38.0, 0.0], [40.0, 0.0]),
        ];
        let into_arc_in_lines = [
            line([40.0, 5.0], [41.0, 6.0]),
            line([41.0, 6.0], [43.0, 8.0]),
            line([43.0, 8.0], [61.0, 26.0]),
            arc([61.0, 26.0], [51.0, 36.0], 0.5),
        ];
        let one = |runs: [&[PathSpan]; 3], kept: usize, side: CornerSide| {
            let c = LostRuns::new(&runs, false, kept, side).unwrap();
            assert!(c.adjustments(&reach(8.0, 0.0)).is_empty(), "{side:?}");
            let mut got = c.adjustments(&reach(20.0, 0.0));
            assert_eq!(got.len(), 1, "{side:?}: {got:?}");
            let (extends, prism) = match got.remove(0) {
                MitreAdjustment::Remove(prism) => (true, prism),
                MitreAdjustment::Add(prism) => (false, prism),
            };
            let corners: Vec<Vec3> = prism
                .outline
                .segs
                .iter()
                .map(|s| prism.plane.to_world(s.start()))
                .collect();
            (extends, corners)
        };
        for (kept, side) in [(0, CornerSide::Before), (2, CornerSide::After)] {
            let (extends, corners) = one([&first, &middle, &last], kept, side);
            for runs in [
                [&first[..], &middle[..], &into_arc[..]],
                [&out_of_arc[..], &middle[..], &last[..]],
                [&out_of_arc[..], &middle[..], &into_arc[..]],
                [&first[..], &middle[..], &into_arc_in_lines[..]],
                [&out_of_arc_in_lines[..], &middle[..], &last[..]],
                [
                    &out_of_arc_in_lines[..],
                    &middle[..],
                    &into_arc_in_lines[..],
                ],
            ] {
                let (also, found) = one(runs, kept, side);
                assert_eq!(also, extends, "{side:?}");
                assert_eq!(found.len(), corners.len(), "{side:?}");
                for p in &corners {
                    let near = found.iter().any(|q| q.dist(*p) < 1e-9);
                    assert!(near, "{side:?}: no {p:?} in {found:?}");
                }
            }
        }
    }

    #[test]
    fn a_path_turns_into_a_line_at_a_corner_only() {
        let (run, at_it) = (line([0.0, 0.0], [10.0, 0.0]), at(4.0, 0.0));
        assert!(turns_into(&line([0.0, 5.0], [0.0, 0.0]), &run, at_it));
        // On along the run, and a hair out of line with it.
        assert!(!turns_into(&line([-5.0, 0.0], [0.0, 0.0]), &run, at_it));
        assert!(!turns_into(&line([-5.0, 1e-3], [0.0, 0.0]), &run, at_it));
        // Beside the run, and no line at all.
        assert!(!turns_into(
            &line([0.0, 5.0], [0.0, 0.0]),
            &run,
            at(4.0, 0.1)
        ));
        assert!(!turns_into(&run, &arc([0.0, 0.0], [0.0, 5.0], 1.0), at_it));
    }

    #[test]
    fn lines_drawn_one_after_another_are_one_line() {
        let (a, b, c) = ([1.0, 2.0], [4.0, 6.0], [7.0, 10.0]);
        assert_eq!(one_line(&[line(a, b), line(b, c)]), Some(line(a, c)));
        assert_eq!(one_line(&[line(a, b)]), Some(line(a, b)));
        assert_eq!(one_line(&[line(a, b), line(b, [7.0, 10.001])]), None);
        // Back on itself, or not a line at all.
        assert_eq!(one_line(&[line(a, c), line(c, b)]), None);
        assert_eq!(one_line(&[arc(a, b, 1.0)]), None);
        assert_eq!(one_line(&[]), None);
    }

    /// The second run, x = 40 from y = 0 to 5, starts at y = d on the left at the level d, so its
    /// start comes past its middle from d = 2.5 on. Nothing is asked for while no run is lost.
    #[test]
    fn an_end_says_where_it_passes_a_point_of_its_run() {
        let path = runs(&[[0.0, 0.0], [40.0, 0.0], [40.0, 5.0], [70.0, 35.0]], 1.0);
        let c = end_of(&path, 1, CornerSide::After).unwrap();
        assert!(c.passes(at(40.0, 2.5), &reach(20.0, 0.0)));
        assert!(!c.passes(at(40.0, 2.5), &reach(8.0, 0.0)));
        // The first run ends at x = 40 - 8.536 there, and at 35 - 0.414 d from then on.
        let c = end_of(&path, 0, CornerSide::Before).unwrap();
        assert!(c.passes(at(30.0, 0.0), &reach(20.0, 0.0)));
        assert!(!c.passes(at(20.0, 0.0), &reach(20.0, 0.0)));
    }

    #[test]
    fn a_mitre_beside_an_arc_is_as_far_from_the_line_as_from_the_arc() {
        // A line to (20, 0), then a quarter arc of radius 30 that sets off along +y and bends
        // back over the line (centre (-10, 0)) or away from it (centre (50, 0)).
        for (center, angle, toward) in [(-10.0, FRAC_PI_2, 1.0), (50.0, -FRAC_PI_2, -1.0)] {
            let c = PathCorner::new(
                &[line([-40.0, 0.0], [20.0, 0.0])],
                &[arc([20.0, 0.0], [center, 0.0], angle)],
            )
            .unwrap();
            assert!(c.inward(CornerSide::Before).dist(Vec3::Y) < 1e-12);
            assert!(c.inward(CornerSide::After).dist(-Vec3::X) < 1e-12);
            for side in [CornerSide::Before, CornerSide::After] {
                let cut = c.cut(side, &reach(6.0, 1.0), 2.0).unwrap();
                let conics: Vec<&Seg2> = cut
                    .outline
                    .segs
                    .iter()
                    .filter(|s| matches!(s, Seg2::Conic { .. }))
                    .collect();
                assert_eq!(conics.len(), 1, "one parabola");
                for i in 0..=20 {
                    let p = cut.plane.to_world(conics[0].point_at(f64::from(i) / 20.0));
                    let from_arc = toward * (30.0 - far(p.x - center, p.y));
                    assert!((p.y - from_arc).abs() < 1e-12, "{side:?}: {p:?}");
                }
                assert!(cut.outline.is_closed(1e-9) && cut.outline.signed_area() > 0.0);
            }
        }
    }

    #[test]
    fn a_mitre_between_arcs_is_as_far_from_both() {
        // Two arcs of radius 25 and 40 about (0, 0) and (c, 0) that cross where x = 15, y = 20,
        // one coming to the crossing and one leaving it, whichever way each of them bends.
        let p = [15.0f64, 20.0];
        let off = (40.0f64 * 40.0 - 400.0).sqrt();
        for (c, before, after) in [
            (15.0 + off, 1.0, 1.0),
            (15.0 + off, 1.0, -1.0),
            (15.0 - off, -1.0, 1.0),
            (15.0 - off, 1.0, -1.0),
        ] {
            let corner = PathCorner::new(
                &[arc(rotate(p, [0.0, 0.0], -before), [0.0, 0.0], before)],
                &[arc(p, [c, 0.0], after)],
            )
            .unwrap();
            let cut = corner
                .cut(CornerSide::After, &reach(5.0, 1.0), 2.0)
                .unwrap();
            // the section moves to one side of both arcs: the inside of the corner
            let n = corner.inward(CornerSide::Before);
            let s = -(n.x * p[0] + n.y * p[1]).signum();
            let m = corner.inward(CornerSide::After);
            let t = -(m.x * (p[0] - c) + m.y * p[1]).signum();
            let mut seen = 0;
            for seg in &cut.outline.segs {
                if let Seg2::Conic { .. } = seg {
                    seen += 1;
                    for i in 0..=20 {
                        let q = cut.plane.to_world(seg.point_at(f64::from(i) / 20.0));
                        let d = s * (25.0 - far(q.x, q.y));
                        let e = t * (40.0 - far(q.x - c, q.y));
                        assert!(
                            (d - e).abs() < 1e-11 && d > -1e-11,
                            "{c} {before} {after}: {d} {e}"
                        );
                    }
                }
            }
            assert_eq!(seen, 1, "{c} {before} {after}");
            assert!(cut.outline.is_closed(1e-9));
        }
    }

    fn rotate(p: [f64; 2], c: [f64; 2], t: f64) -> [f64; 2] {
        let q = crate::path::rotate_about(at(p[0], p[1]), at(c[0], c[1]), Vec3::Z, t);
        [q.x, q.y]
    }

    /// Round a half disc of radius 10 the line and the arc come no farther apart than 5, half way
    /// along both: a section 7 wide ends the mitre there, square to each.
    #[test]
    fn a_mitre_ends_where_the_two_sides_stand_opposite() {
        let c = PathCorner::new(
            &[arc([10.0, 0.0], [0.0, 0.0], PI)],
            &[line([-10.0, 0.0], [10.0, 0.0])],
        )
        .unwrap();
        // Before the line: from the corner (-10, 0) up the parabola y = 5 - x^2 / 20 to (0, 5),
        // up to the reach 7 + 0.351, back to the corner, and round the lead of 2 (and 5 % of it).
        let (top, spare) = (7.351, 0.351);
        let cut = c.cut(CornerSide::After, &reach(7.0, 0.0), 2.0).unwrap();
        let below = 10.0 * 5.0 - 1000.0 / 60.0;
        // The outer part: the lead's length by the outline's height, less the triangle over the
        // plane at 45 degrees.
        let (lead, outer) = (2.101, spare);
        let want = 10.0 * top - below + lead * (top + outer) - 0.5 * outer * outer;
        let got = cut.outline.signed_area();
        assert!((got - want).abs() < 1e-9, "{got} vs {want}");
        // A section that reaches the arc's centre has no mitre here.
        assert!(c.cut(CornerSide::After, &reach(10.0, 0.0), 0.0).is_none());
    }

    #[test]
    fn a_mitre_goes_on_over_the_next_segment_of_a_side() {
        // A square corner at (0, 0) whose way out is 3 long before it bends in with radius 20: a
        // section 8 wide has its mitre halving the corner to (3, 3), then beside the arc.
        let c = PathCorner::new(
            &[line([0.0, 30.0], [0.0, 0.0])],
            &[
                line([0.0, 0.0], [3.0, 0.0]),
                arc([3.0, 0.0], [3.0, 20.0], 1.2),
            ],
        )
        .unwrap();
        let cut = c.cut(CornerSide::Before, &reach(8.0, 0.0), 1.0).unwrap();
        let mut conics = 0;
        for s in &cut.outline.segs {
            if let Seg2::Conic { .. } = s {
                conics += 1;
                for i in 0..=10 {
                    let p = cut.plane.to_world(s.point_at(f64::from(i) / 10.0));
                    assert!((p.x - (20.0 - far(p.x - 3.0, p.y - 20.0))).abs() < 1e-12);
                }
            }
        }
        assert_eq!(conics, 1);
        assert!(cut.outline.is_closed(1e-9));
        // Narrower than the straight part is long, the mitre is the plane.
        assert!(c.cut(CornerSide::Before, &reach(2.5, 0.0), 1.0).is_none());
    }

    #[test]
    fn a_mitre_says_whether_it_is_near_the_plane() {
        // A line into (0, 0) and an arc of radius R out of it, square to it: d in from both, the
        // mitre is d^2 / (2 R sqrt 2) off the plane. A section reaches in by 5 % and more past d.
        let near = |radius: f64, d: f64| {
            let c = PathCorner::new(
                &[line([-40.0, 0.0], [0.0, 0.0])],
                &[arc([0.0, 0.0], [-radius, 0.0], 40.0 / radius)],
            )
            .unwrap();
            c.cut(CornerSide::After, &reach(d, 0.0), 1.0)
                .map(|cut| cut.near_plane)
        };
        assert_eq!(near(1e5, 0.4), None); // 6e-7 off with the margin
        assert_eq!(near(1e4, 10.0), Some(true)); // 0.004
        assert_eq!(near(5e3, 10.0), Some(false)); // 0.008
        // 5e-5 is near for a section 0.4 wide, but not for one 0.01 wide.
        assert_eq!(near(1e3, 0.35), Some(true));
        assert_eq!(near(0.8, 0.01), Some(false));
    }

    #[test]
    fn a_mitre_goes_on_past_the_end_of_a_short_side() {
        // An arc of radius 100 about (0, 100) into a square corner at (0, 0), and a way out only 5
        // long: a section 10 wide goes on being mitred beside the line on past (0, 5).
        let start = rotate([0.0, 0.0], [0.0, 100.0], -0.3);
        let c = PathCorner::new(
            &[arc(start, [0.0, 100.0], 0.3)],
            &[line([0.0, 0.0], [0.0, 5.0])],
        )
        .unwrap();
        for side in [CornerSide::Before, CornerSide::After] {
            let cut = c.cut(side, &reach(10.0, 0.0), 1.0).unwrap();
            let mut highest = 0.0f64;
            for s in &cut.outline.segs {
                if let Seg2::Conic { .. } = s {
                    for i in 0..=10 {
                        let p = cut.plane.to_world(s.point_at(f64::from(i) / 10.0));
                        assert!((-p.x - (100.0 - far(p.x, p.y - 100.0))).abs() < 1e-11);
                        highest = highest.max(-p.x);
                    }
                }
            }
            assert!(highest > 10.0, "{side:?}: {highest}");
            assert!(cut.outline.is_closed(1e-9));
        }
    }

    #[test]
    fn a_cut_stays_clear_of_the_other_end_of_its_run() {
        // A circle of radius 20 closed by a chord 1 long, a section 15 wide carried on by 0.015:
        // the circle's other end stands 1 behind its start.
        let up = (400.0f64 - 0.25).sqrt();
        let turn = 2.0 * PI - 2.0 * crate::det::asin(0.025);
        let c = PathCorner::new(
            &[line([-0.5, 0.0], [0.5, 0.0])],
            &[arc([0.5, 0.0], [0.0, up], turn)],
        )
        .unwrap();
        let cut = c.cut(CornerSide::After, &reach(15.0, 0.0), 0.015).unwrap();
        for s in &cut.outline.segs {
            for i in 0..=10 {
                let p = cut.plane.to_world(s.point_at(f64::from(i) / 10.0));
                assert!(p.x > 0.0 || p.y > 15.0, "{p:?}");
            }
        }
    }

    /// A line up y to (0, 20), a right-angle corner, then an arc about (0, 17) bending on to the
    /// left. The plane halving the corner has the normal (-1, 1)/√2 toward the arc, and the arc's
    /// centre stands 3 sin 45° = 2.1213 behind it, so the arc comes at most 3 - 2.1213 = 0.8787
    /// past it, where its radius points along that normal: at (0, 17) + 3 (-1, 1)/√2, an eighth
    /// of a turn on. A section reaching 1 in from the path is still 0.1213 behind the plane there,
    /// on round any arc past it; one reaching 0.5 in is past it first (by 0.3787). So is one
    /// reaching 1 round an arc of radius 3.5 (1.0251 past) or 4 (1.1716). Past a corner of 60
    /// degrees an arc of radius 2 comes 2 (1 - sin 30°) = 1 past the plane: a section reaching 1
    /// in only touches it, which is not past it. An arc of a twelfth of a turn ends before it turns
    /// back; one bending the other way, about (0, 23), comes past the plane by 2.1213 + 3, with the
    /// section's points 2.1213 + 2 and more; the line, followed back from the corner, never turns
    /// back. The same path the other way round turns back at the same point, before the corner.
    #[test]
    fn a_tight_arc_past_a_corner_turns_back_before_the_section_is_past_its_plane() {
        let up = [line([0.0, 0.0], [0.0, 20.0])];
        let bend = |radius: f64, angle: f64| [arc([0.0, 20.0], [0.0, 20.0 - radius], angle)];
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let top = Vec3::new(-3.0 * h, 17.0 + 3.0 * h, 0.0);
        for angle in [FRAC_PI_2, PI, 1.5 * PI] {
            let c = PathCorner::new(&up, &bend(3.0, angle)).unwrap();
            let back = c.turns_back(CornerSide::After, &reach(1.0, 1.0)).unwrap();
            assert!(back.dist(top) < 1e-12, "{angle}: {back:?}");
            assert!(c.turns_back(CornerSide::After, &reach(0.5, 1.0)).is_none());
            assert!(c.turns_back(CornerSide::Before, &reach(1.0, 1.0)).is_none());
        }
        for radius in [3.5, 4.0] {
            let c = PathCorner::new(&up, &bend(radius, PI)).unwrap();
            assert!(
                c.turns_back(CornerSide::After, &reach(1.0, 1.0)).is_none(),
                "{radius}"
            );
        }
        let sixty =
            PathCorner::new(&up, &[arc([0.0, 20.0], [-1.0, 20.0 - 3f64.sqrt()], PI)]).unwrap();
        assert!(
            sixty
                .turns_back(CornerSide::After, &reach(1.0, 1.0))
                .is_some()
        );
        assert!(
            sixty
                .turns_back(CornerSide::After, &reach(0.9, 1.0))
                .is_none()
        );
        let short = PathCorner::new(&up, &bend(3.0, PI / 6.0)).unwrap();
        assert!(
            short
                .turns_back(CornerSide::After, &reach(1.0, 1.0))
                .is_none()
        );
        let away = PathCorner::new(&up, &[arc([0.0, 20.0], [0.0, 23.0], -PI)]).unwrap();
        assert!(
            away.turns_back(CornerSide::After, &reach(1.0, 1.0))
                .is_none()
        );
        let reversed = PathCorner::new(
            &[arc([0.0, 14.0], [0.0, 17.0], -PI)],
            &[line([0.0, 20.0], [0.0, 0.0])],
        )
        .unwrap();
        let back = reversed
            .turns_back(CornerSide::Before, &reach(1.0, 1.0))
            .unwrap();
        assert!(back.dist(top) < 1e-12, "{back:?}");
    }

    /// The same corner with 1 along -x before an arc of radius 3 about (-1, 17): its centre stands
    /// (1 - 3)/√2 = -1.4142 from the plane halving the corner, so the path comes 3 - 1.4142 =
    /// 1.5858 past it, at (-1, 17) + 3 (-1, 1)/√2. A section reaching 2 in is 0.4142 behind there,
    /// one reaching 1.5 is past it. One reaching 3 or 3.5 in reaches the arc's centre: not known.
    #[test]
    fn a_side_turns_back_on_its_second_segment() {
        let up = [line([0.0, 0.0], [0.0, 20.0])];
        let on = [
            line([0.0, 20.0], [-1.0, 20.0]),
            arc([-1.0, 20.0], [-1.0, 17.0], PI),
        ];
        let c = PathCorner::new(&up, &on).unwrap();
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let back = c.turns_back(CornerSide::After, &reach(2.0, 1.0)).unwrap();
        assert!(
            back.dist(Vec3::new(-1.0 - 3.0 * h, 17.0 + 3.0 * h, 0.0)) < 1e-12,
            "{back:?}"
        );
        assert!(c.turns_back(CornerSide::After, &reach(1.5, 1.0)).is_none());
        for inner in [3.0, 3.5] {
            assert!(
                c.turns_back(CornerSide::After, &reach(inner, 1.0))
                    .is_none()
            );
        }
    }

    /// The corner above, the side after it ending before it turns back. An arc of radius 3
    /// through a twelfth of a turn ends at (0, 17) + 3 (cos 120°, sin 120°) = (-1.5, 19.598),
    /// 3 sin 75° - 3 sin 45° = 0.7765 past the plane: a section reaching 1 in, on a circle of
    /// radius 2 there, is 2 sin 75° - 3 sin 45° = -0.189, still behind it; one reaching 0.5 in is
    /// 2.5 sin 75° - 3 sin 45° = 0.2935 past it. A line 0.5 long is past the plane, for a section
    /// reaching d in, d tan 45° = d along: one reaching 1 in is not by its end, at (-0.5, 20), one
    /// reaching 0.4 in is, and one reaching 0.5 in comes onto the plane just there, so its walls
    /// end on the plane and none are left behind. A section from 0.6 to 1 in is wholly behind the
    /// plane there: the plane never crosses its walls, and it is not said to leave any behind. An eighth of a turn ends where it turns back:
    /// either way, part of a section reaching 1 in is left behind.
    #[test]
    fn a_side_that_ends_before_the_section_is_past_the_plane_leaves_part_of_it_behind() {
        let up = [line([0.0, 0.0], [0.0, 20.0])];
        let twelfth = PathCorner::new(&up, &[arc([0.0, 20.0], [0.0, 17.0], PI / 6.0)]).unwrap();
        let end = twelfth
            .ends_behind(CornerSide::After, &reach(1.0, 1.0))
            .unwrap();
        let h = 3f64.sqrt() / 2.0;
        assert!(
            end.dist(Vec3::new(-1.5, 17.0 + 3.0 * h, 0.0)) < 1e-12,
            "{end:?}"
        );
        assert!(
            twelfth
                .turns_back(CornerSide::After, &reach(1.0, 1.0))
                .is_none()
        );
        assert!(
            twelfth
                .ends_behind(CornerSide::After, &reach(0.5, 1.0))
                .is_none()
        );
        let short = PathCorner::new(&up, &[line([0.0, 20.0], [-0.5, 20.0])]).unwrap();
        let end = short
            .ends_behind(CornerSide::After, &reach(1.0, 1.0))
            .unwrap();
        assert!(end.dist(Vec3::new(-0.5, 20.0, 0.0)) < 1e-12, "{end:?}");
        assert!(
            short
                .ends_behind(CornerSide::After, &reach(0.4, 1.0))
                .is_none()
        );
        assert!(
            short
                .ends_behind(CornerSide::After, &reach(0.5, 1.0))
                .is_none()
        );
        assert!(
            short
                .ends_behind(CornerSide::After, &reach(1.0, -0.6))
                .is_none()
        );
        let eighth = PathCorner::new(&up, &[arc([0.0, 20.0], [0.0, 17.0], PI / 4.0)]).unwrap();
        let section = reach(1.0, 1.0);
        assert!(
            eighth
                .turns_back(CornerSide::After, &section)
                .or_else(|| eighth.ends_behind(CornerSide::After, &section))
                .is_some()
        );
    }

    #[test]
    fn a_mitre_beside_a_free_curve_is_not_known() {
        let free = PathSpan::Curve {
            plane: Plane::XY,
            seg: Seg2::Cubic {
                p0: Vec2::new(40.0, 0.0),
                p1: Vec2::new(40.0, 40.0),
                p2: Vec2::new(-40.0, 40.0),
                p3: Vec2::new(-40.0, 0.0),
            },
        };
        let base = line([-40.0, 0.0], [40.0, 0.0]);
        for c in [
            PathCorner::new(&[base], &[free]),
            PathCorner::new(&[free], &[base]),
        ] {
            for side in [CornerSide::Before, CornerSide::After] {
                let cut = c.as_ref().and_then(|c| c.cut(side, &reach(8.0, 0.0), 2.0));
                assert!(cut.is_none(), "{side:?}");
            }
        }
    }

    /// How far from the corner a cut's outline goes.
    fn farthest(cut: &MitreCut) -> f64 {
        cut.outline
            .segs
            .iter()
            .map(|s| cut.plane.to_world(s.start()).dist(cut.plane.origin))
            .fold(0.0, f64::max)
    }

    #[test]
    fn a_mitre_ends_where_two_sides_end_facing_each_other() {
        // A quarter disc: a line to its corner and the quarter arc of radius r back over it. The
        // arc ends over the line's other end, r / 2 from both: the mitre ends there, with sides
        // that turn a hair less or more too, though the straight lines on from them part.
        for r in [6.0, 8.0, 10.0, 0.3, 1234.5] {
            for (hair, lead) in [0.0, 1e-13, 1e-10, 1e-8, 1e-6, 1e-4, 1e-2]
                .into_iter()
                .flat_map(|h| [h, -h])
                .flat_map(|h| [(h, 0.0), (h, 0.02), (h, r)])
            {
                for (x, y) in [(0.0, 0.0), (10.0, 20.0)] {
                    let c = PathCorner::new(
                        &[line([x, y], [x + r, y])],
                        &[arc([x + r, y], [x, y], FRAC_PI_2 - hair)],
                    )
                    .unwrap()
                    .carried_on([lead; 2]);
                    for side in [CornerSide::Before, CornerSide::After] {
                        let cut = c.cut(side, &reach(0.6 * r, 0.0), 0.02).unwrap();
                        assert!(cut.outline.is_closed(1e-9 * r.max(1.0)));
                        assert!(
                            farthest(&cut) < 1.2 * r + 1.5 * lead + 1.0,
                            "{r} {hair}: {cut:?}"
                        );
                        // The parabola's end: over the arc's centre, half the radius up.
                        let end = Vec3::new(-r, 0.5 * r, 0.0);
                        let near = cut
                            .outline
                            .segs
                            .iter()
                            .flat_map(|s| [s.start(), s.end()])
                            .map(|p| cut.plane.to_world(p) - c.at())
                            .map(|p| Vec3::new(p.x, p.y, 0.0).dist(end))
                            .fold(f64::MAX, f64::min);
                        assert!(near < 1e-3 * r + 2.0 * r * hair.abs(), "{r} {hair}: {near}");
                    }
                }
            }
        }
    }
}
