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
//! A round tube has the same mitre on the outside too, where both sides are carried on past the
//! corner along their own line or arc: its walls meet where they are equally far from both
//! ([`PathCorner::round_cut`]).
//!
//! Beside a free curve (an ellipse, a spline) the locus is no conic: that mitre is not known here.
//!
//! Where a sweep is cut on the plane halving the corner instead, that plane is a mitre only if each
//! side's walls come wholly past it before the side turns back toward it
//! ([`PathCorner::turns_back`]). Beside an arc that bends in tighter than the section reaches, part
//! of the section never comes past the plane: the walls behind it at the corner run on behind it
//! round the whole arc, and no cut on the plane parts the two.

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

/// The most of an arc's circle a round tube's run is carried on past a corner, radians.
const MOST_CARRIED: f64 = 2.0;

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
    /// the same volume, but for about a hundred-thousandth or less. Not said of a round tube's.
    pub near_plane: bool,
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

    /// The segment carried on the other way, past the corner along its own line or circle:
    /// `length` of it, from there to the corner.
    fn before(&self, length: f64) -> Step {
        let (from, round) = match self.round {
            None => (self.from - self.ways[0] * length, None),
            Some(r) => {
                let turn = (length / r.radius).copysign(r.turn);
                let start = r.start - turn;
                let from = r.center + Vec2::from_angle(start) * r.radius;
                (from, Some(Round { start, turn, ..r }))
            }
        };
        let way = match round {
            None => self.ways[0],
            Some(r) => (from - r.center).perp() * (r.turn.signum() / r.radius),
        };
        Step {
            from,
            to: self.from,
            ways: [way, self.ways[0]],
            length,
            round,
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

/// Three straight runs whose two opposite turns can eliminate the middle offset run.
/// After that event the outer runs meet each other, rather than the eliminated run.
#[derive(Clone, Copy, Debug)]
pub struct CollapsedMitre {
    frame: Plane,
    sides: [Step; 3],
    /// The straight runs before the first and after the last of the three, where there are any.
    outside: [Option<Step>; 2],
    meeting: Vec2,
    level: f64,
}

/// How a plane cutter changes after an offset run disappears.
#[derive(Clone, Debug)]
pub enum MitreAdjustment {
    /// Remove this prism from the cutter, extending the surviving sweep run.
    Remove(MitreCut),
    /// Add this prism to the cutter, shortening the surviving sweep run.
    Add(MitreCut),
}

impl CollapsedMitre {
    /// The event between three connected coplanar lines with opposite turns. `outside` are the
    /// spans before the first and after the last, `None` at the path's free ends. `None` for
    /// other spans, neighbours that are no line in the same plane, or parallel outer lines.
    #[must_use]
    pub fn new(spans: [&PathSpan; 3], outside: [Option<&PathSpan>; 2]) -> Option<Self> {
        let [a, b, c] = spans;
        let (_, into) = a.tangents()?;
        let (along, _) = b.tangents()?;
        let axis = into.cross(along).normalized()?;
        let frame = Plane {
            origin: b.start(),
            x: into,
            y: axis.cross(into),
        };
        let straight = |span| match on_plane(span, &frame, axis)? {
            line @ Seg2::Line { .. } => Step::new(&line, 1.0),
            _ => None,
        };
        let mut sides = [straight(a)?, straight(b)?, straight(c)?];
        let [before, after] = outside;
        let mut outside = [None; 2];
        if let Some(span) = before {
            outside[0] = Some(straight(span)?);
        }
        if let Some(span) = after {
            outside[1] = Some(straight(span)?);
        }
        let [first, middle, last] = sides;
        if first.to.dist(middle.from) > FLAT
            || middle.to.dist(last.from) > FLAT
            || middle.ways[1].cross(last.ways[0]) >= 0.0
        {
            return None;
        }
        // On the first bisector p(d) = h*d (its corner is the frame origin).
        // The third offset line reaches it when n2.p(d) - n2.c = d.
        let h = *both_at(&first, &middle, 1.0).first()?;
        let n = last.normals()[0];
        let level = n.dot(last.from) / (n.dot(h) - 1.0);
        if !level.is_finite() || level == 0.0 {
            return None;
        }
        let meeting = h * level;
        // The disappearing side may lie on either side of the path.
        for side in sides.iter_mut().chain(outside.iter_mut().flatten()) {
            side.left = level.signum();
        }
        // Parallel outer offsets have no continuing bisector.
        let [first, _, last] = sides;
        if first.normals()[0].cross(last.normals()[0]) == 0.0 {
            return None;
        }
        Some(Self {
            frame,
            sides,
            outside,
            meeting,
            level: level.abs(),
        })
    }

    /// The corner at the end of the incoming outer run or start of the outgoing one.
    #[must_use]
    pub fn at(&self, side: CornerSide) -> Vec3 {
        let [_, middle, _] = self.sides;
        self.frame.to_world(match side {
            CornerSide::Before => middle.from,
            CornerSide::After => middle.to,
        })
    }

    /// The offset direction on an outer run toward the disappearing side.
    #[must_use]
    pub fn inward(&self, side: CornerSide) -> Vec3 {
        let [first, _, last] = self.sides;
        let n = match side {
            CornerSide::Before => first.normals()[0],
            CornerSide::After => last.normals()[0],
        };
        self.frame.x * n.x + self.frame.y * n.y
    }

    /// The prism's axis, perpendicular to the path plane.
    #[must_use]
    pub fn axis(&self) -> Vec3 {
        self.frame.x.cross(self.frame.y)
    }

    /// Whether the section is square to the selected outer run, so its points keep
    /// their signed offset and height throughout the two turns.
    #[must_use]
    pub fn is_square(&self, section: &Plane, side: CornerSide) -> bool {
        let [first, _, last] = self.sides;
        let t = match side {
            CornerSide::Before => first.ways[0],
            CornerSide::After => last.ways[0],
        };
        let way = self.frame.x * t.x + self.frame.y * t.y;
        section
            .x
            .cross(section.y)
            .normalized()
            .is_some_and(|n| n.cross(way).len() <= SMOOTH)
            && section.height(self.at(side)).abs() <= FLAT
    }

    /// Whether both outer runs still have length at `level`, between their mitre and their
    /// corners with the runs outside. Where one of them has gone too, other runs meet there and
    /// this event alone says nothing about the cut.
    fn outer_runs_last(&self, level: f64) -> bool {
        let [first, _, last] = self.sides;
        let [before, after] = self.outside;
        let corner = |a: &Step, b: &Step| both_at(a, b, level).first().copied();
        let ends = || {
            let mitre = corner(&first, &last)?;
            let start = match before {
                Some(b) => corner(&b, &first)?,
                None => first.from,
            };
            let end = match after {
                Some(a) => corner(&last, &a)?,
                None => last.to,
            };
            Some((
                (mitre - start).dot(first.ways[0]),
                (end - mitre).dot(last.ways[0]),
            ))
        };
        ends().is_some_and(|(a, b)| a > NO_LENGTH && b > NO_LENGTH)
    }

    /// Beyond the collapse, end the run on the outer runs' bisector. Change the cutter
    /// rather than the body, so the original profile still decides where material lies.
    /// `None` where an outer run is gone already when the middle one collapses: the cut there is
    /// that of the runs that are left.
    #[must_use]
    pub fn adjustment(&self, side: CornerSide, section: &SectionReach) -> Option<MitreAdjustment> {
        let SectionReach {
            inner,
            outer,
            up,
            down,
        } = *section;
        if ![inner, outer, up, down].iter().all(|x| x.is_finite())
            || inner <= self.level
            || !self.outer_runs_last(self.level)
            || !self.outer_runs_last(inner)
        {
            return None;
        }
        let [first, middle, last] = self.sides;
        let reach = inner + 0.05 * (inner + outer.max(0.0)) + 1e-3;
        let old = match side {
            CornerSide::Before => both_at(&first, &middle, reach),
            CornerSide::After => both_at(&middle, &last, reach),
        };
        let old = *old.first()?;
        let new = *both_at(&first, &last, reach).first()?;
        if !old.is_finite() || !new.is_finite() {
            return None;
        }
        let axis = self.axis();
        let pad = 0.05 * (up + down).max(0.0) + 1e-3;
        let prism = MitreCut {
            plane: Plane {
                origin: self.frame.origin - axis * (down + pad),
                ..self.frame
            },
            outline: Loop2::polygon(&[self.meeting, old, new]).ccw(),
            direction: axis,
            height: up + down + 2.0 * pad,
            near_plane: false,
        };
        let extends = match side {
            CornerSide::Before => (new - old).dot(first.ways[0]) > 0.0,
            CornerSide::After => (new - old).dot(last.ways[0]) < 0.0,
        };
        Some(if extends {
            MitreAdjustment::Remove(prism)
        } else {
            MitreAdjustment::Add(prism)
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
        segs.extend(mitre.pieces.iter().copied());
        // ... square to this side past what the section reaches ...
        // ... back beside the path to the corner ...
        segs.extend(back_beside(steps, foot, &mitre)?);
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

    /// What the mitre takes along `side` from a round tube of `radius` about the path, whose two
    /// runs are carried on past the corner by `lead`, each along its own line or arc there: all
    /// that is nearer to the other run, on the inside of the corner and on its outside. The two
    /// runs' walls meet in it. `None` where that mitre is not known: as for [`PathCorner::cut`],
    /// and where the runs are not carried on far enough to meet, or round too much of a circle.
    #[must_use]
    pub fn round_cut(&self, side: CornerSide, radius: f64, lead: f64) -> Option<MitreCut> {
        if !(radius.is_finite() && lead.is_finite() && radius > FLAT) {
            return None;
        }
        let spare = 0.1 * radius + 1e-3;
        let mitre = self.mitre(radius, radius + spare)?;
        let [before, after] = &mitre.sides;
        let (steps, foot) = match side {
            CornerSide::Before => (before, mitre.feet[0]),
            CornerSide::After => (after, mitre.feet[1]),
        };
        let (a, b) = (before.first()?, after.first()?);
        // Outside the corner the levels are negative, down to an arc's centre there.
        let mut outer = radius + spare;
        for r in [a, b].iter().filter_map(|s| s.round) {
            if r.radius <= radius + FLAT {
                return None;
            }
            if r.toward < 0.0 {
                outer = outer.min(0.5 * (radius + r.radius));
            }
        }
        let halving =
            (self.normal(CornerSide::Before) + self.normal(CornerSide::After)).normalized()?;
        let end = both_at(a, b, -outer)
            .into_iter()
            .filter(|q| q.is_finite() && q.dot(halving) < 0.0)
            .min_by(|p, q| p.len().total_cmp(&q.len()))?;
        let outside = mitre_piece(a, b, end, Vec2::ZERO)?;
        // (the piece found is the one from the corner on: as far from both all along)
        let slack = 1e-6 * (1.0 + radius);
        let known = [0.25, 0.5, 0.75].into_iter().all(|t| {
            let p = outside.point_at(t);
            let level = a.level(p);
            (level - b.level(p)).abs() <= slack && level < slack && level > -outer - slack
        });
        if !known {
            return None;
        }
        let first = steps.first()?;
        let behind = 1.05 * lead + 1e-3;
        if first
            .round
            .is_some_and(|r| behind > MOST_CARRIED * r.radius)
        {
            return None;
        }
        let carried = first.before(behind);
        // How far past the corner the end's foot lies, and how far along `carried` from its start.
        let past = match first.round {
            None => -first.along(end),
            Some(r) => {
                let (u, v) = (first.from - r.center, end - r.center);
                -crate::det::atan2(u.cross(v), u.dot(v)) * r.turn.signum() * r.radius
            }
        };
        if past >= lead {
            return None;
        }
        // From the outside in along the mitre, back beside the path to the corner and on past it,
        // across the run's end there, and along its outside.
        let mut segs = vec![outside];
        segs.extend(mitre.pieces.iter().copied());
        segs.extend(back_beside(steps, foot, &mitre)?);
        segs.push(carried.moved_back(mitre.reach, behind));
        let out = carried.moved_back(-outer, behind - past).reversed();
        let inside = carried.from + carried.normals()[0] * mitre.reach;
        segs.push(Seg2::Line {
            a: inside,
            b: out.start(),
        });
        segs.push(out);
        segs.retain(|s| s.length() > NO_LENGTH);
        let pad = 0.1 * radius + 1e-3;
        Some(MitreCut {
            plane: Plane {
                origin: self.at() + self.axis * -(radius + pad),
                ..self.frame
            },
            outline: Loop2 { segs }.ccw(),
            direction: self.axis,
            height: 2.0 * (radius + pad),
            near_plane: false,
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

/// From the end of `mitre`, whose foot is on `steps[foot]`, square to that side past what the
/// section reaches, and back beside the side to the corner.
fn back_beside(steps: &[Step], foot: usize, mitre: &Mitre) -> Option<Vec<Seg2>> {
    let last = steps.get(foot)?;
    let far = mitre.end + last.inward(mitre.end)? * (mitre.reach - mitre.level);
    let mut segs = vec![Seg2::Line {
        a: mitre.end,
        b: far,
    }];
    for (i, step) in steps.iter().enumerate().take(foot + 1).rev() {
        let along = if i == foot {
            step.along(mitre.end).min(step.length)
        } else {
            step.length
        };
        segs.push(step.moved_back(mitre.reach, along));
    }
    Some(segs)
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

    /// The path (0, 0), (40, 0), (40, 5), then 6 long at 45 degrees, then up. The second run
    /// goes at d1 = 5 / (2 - sqrt(2)) = 8.536 to the left. From there the third shortens at both
    /// ends by (sqrt(2) - 1) for each unit of d, so it goes at d1 + 3 / (sqrt(2) - 1) = 15.778.
    /// Below that the outer runs' mitre holds; past it the first and the fourth run meet, which
    /// this event doesn't describe.
    #[test]
    fn a_mitre_past_a_second_lost_run_is_left_alone() {
        let end = [40.0 + 18.0_f64.sqrt(), 5.0 + 18.0_f64.sqrt()];
        for mirror in [1.0, -1.0] {
            let at = |p: [f64; 2]| [p[0], mirror * p[1]];
            let path = [
                line([0.0, 0.0], [40.0, 0.0]),
                line([40.0, 0.0], at([40.0, 5.0])),
                line(at([40.0, 5.0]), at(end)),
            ];
            let up = line(at(end), at([end[0], end[1] + 30.0]));
            let c = CollapsedMitre::new(path.each_ref(), [None, Some(&up)])
                .unwrap_or_else(|| panic!("mirror {mirror}: no event"));
            for side in [CornerSide::Before, CornerSide::After] {
                for (inner, holds) in [(8.0, false), (12.0, true), (15.7, true), (15.8, false)] {
                    assert_eq!(
                        c.adjustment(side, &reach(inner, 1.0)).is_some(),
                        holds,
                        "mirror {mirror}, {side:?}, inner {inner}"
                    );
                }
            }
        }
    }

    #[test]
    fn opposite_mitres_continue_between_the_surviving_offset_lines() {
        // Offset corners: (40-d,d), (40-d,5+(sqrt(2)-1)*d).
        // They meet at d=5/(2-sqrt(2)). Beyond that event the outer lines
        // y=d and y=x-35+sqrt(2)*d meet at (35+(1-sqrt(2))*d,d).
        let root = 2.0_f64.sqrt();
        for mirror in [1.0, -1.0] {
            let path = [
                line([0.0, 0.0], [40.0, 0.0]),
                line([40.0, 0.0], [40.0, mirror * 5.0]),
                line([40.0, mirror * 5.0], [70.0, mirror * 35.0]),
            ];
            let c = CollapsedMitre::new(path.each_ref(), [None; 2])
                .unwrap_or_else(|| panic!("mirror {mirror}: no event"));
            assert!((c.level - 5.0 / (2.0 - root)).abs() < 1e-12, "{mirror}");
            for side in [CornerSide::Before, CornerSide::After] {
                assert!(
                    c.adjustment(side, &reach(8.0, 0.0)).is_none(),
                    "{mirror}: {side:?}"
                );
                let change = c
                    .adjustment(side, &reach(20.0, 0.0))
                    .unwrap_or_else(|| panic!("mirror {mirror}, side {side:?}: no adjustment"));
                let ((CornerSide::Before, MitreAdjustment::Remove(relief))
                | (CornerSide::After, MitreAdjustment::Add(relief))) = (side, change)
                else {
                    panic!("mirror {mirror}, side {side:?}: wrong cutter change")
                };
                // Its two rays share the exact event point. The third vertex is on
                // the virtual bisector, n0.p = n2.(p-c), not the vanished line.
                let [first, _, last] = c.sides;
                let vertices: Vec<Vec2> = relief.outline.segs.iter().map(Seg2::start).collect();
                assert!(
                    vertices.iter().any(|p| p.dist(c.meeting) < 1e-12),
                    "{mirror}: {side:?}"
                );
                assert!(
                    vertices.iter().any(|p| {
                        (first.level(*p) - last.level(*p)).abs() < 1e-12 && first.level(*p) > 20.0
                    }),
                    "{mirror}: {side:?}"
                );
            }
        }
        let same_turn = [
            line([0.0, 0.0], [40.0, 0.0]),
            line([40.0, 0.0], [40.0, 5.0]),
            line([40.0, 5.0], [10.0, 35.0]),
        ];
        assert!(CollapsedMitre::new(same_turn.each_ref(), [None; 2]).is_none());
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

    /// A tube of radius 3 along a line into an arc of radius 25 leaving it at 30 degrees, and
    /// along two arcs bending either way: past the corner outside, and inside it, the outline
    /// keeps as far from both paths carried on, and the two sides' cuts share that edge.
    #[test]
    fn a_round_tube_is_cut_where_its_runs_carried_on_meet() {
        let kink = 30_f64.to_radians();
        let on = |left: f64| {
            let n = Vec2::from_angle(kink + left * FRAC_PI_2) * 25.0;
            arc([0.0, 0.0], [n.x, n.y], left * 1.0)
        };
        for (into, out) in [
            (line([-40.0, 0.0], [0.0, 0.0]), on(1.0)),
            (line([-40.0, 0.0], [0.0, 0.0]), on(-1.0)),
            (arc([-15.0, -15.0], [0.0, -15.0], -FRAC_PI_2), on(1.0)),
        ] {
            let corner = PathCorner::new(&[into], &[out]).unwrap();
            let cuts = [CornerSide::Before, CornerSide::After]
                .map(|side| corner.round_cut(side, 3.0, 5.0).unwrap());
            let steps = [&corner.sides[0][0], &corner.sides[1][0]];
            for cut in &cuts {
                assert!(cut.outline.signed_area() > 0.0);
                let segs = &cut.outline.segs;
                for (s, next) in segs.iter().zip(segs.iter().cycle().skip(1)) {
                    assert!(s.end().dist(next.start()) < 1e-6, "{s:?} {next:?}");
                }
                let both: Vec<&Seg2> = segs
                    .iter()
                    .filter(|s| {
                        [0.0, 0.3, 0.7, 1.0].into_iter().all(|t| {
                            let p = s.point_at(t);
                            (steps[0].level(p) - steps[1].level(p)).abs() < 1e-6
                        })
                    })
                    .collect();
                let levels = both
                    .iter()
                    .flat_map(|s| [s.start(), s.end()])
                    .map(|p| steps[0].level(p));
                let (lo, hi) = levels.fold((0.0_f64, 0.0_f64), |(l, h), x| (l.min(x), h.max(x)));
                assert!(lo < -3.0 && hi > 3.0, "{lo} {hi}");
            }
        }
        // carried on too little to meet outside
        let corner = PathCorner::new(&[line([-40.0, 0.0], [0.0, 0.0])], &[on(1.0)]).unwrap();
        assert!(corner.round_cut(CornerSide::Before, 3.0, 0.1).is_none());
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
