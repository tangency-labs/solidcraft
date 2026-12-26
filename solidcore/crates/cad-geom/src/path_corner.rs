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
//! stand on, until the section reaches no farther, a side of the path ends, or the two feet stand
//! opposite each other, where the distance stops growing and the corner's mitre with it.
//!
//! Beside a free curve (an ellipse, a spline) the locus is no conic: that mitre is not known here.

use cad_values::{Loop2, Plane, Seg2, Vec2, Vec3};

use crate::loop_corner::circles_cross;
use crate::path::PathSpan;
use crate::prelude::*;

/// How far two segments of one side may be out of tangent, radians, and a segment out of the
/// corner's plane.
const SMOOTH: f64 = 1e-7;

/// A mitre that leaves the plane halving the corner by no more than this (mm) is that plane.
const FLAT: f64 = 1e-6;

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
    /// Whether `sides` holds the whole of each side.
    whole: [bool; 2],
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
        })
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
        let spare = 0.05 * (inner + outer.max(0.0)) + 1e-3;
        let outer = outer.max(0.0) + spare;
        let mitre = self.mitre(inner, inner + spare)?;
        let halving =
            (self.normal(CornerSide::Before) + self.normal(CornerSide::After)).normalized()?;
        let off = |p: Vec2| halving.cross(p).abs() > FLAT;
        if !mitre.pieces.iter().any(|s| match *s {
            Seg2::Conic { a, apex, b, .. } => off(a) || off(apex) || off(b),
            _ => off(s.start()) || off(s.end()),
        }) {
            return None;
        }
        let normal = self.normal(side);
        let steps = self.steps(side);
        let foot = match side {
            CornerSide::Before => mitre.feet[0],
            CornerSide::After => mitre.feet[1],
        };
        let cos = halving.dot(normal);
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
        let on = steps.first()?.ways[0]
            * -(lead.max(outer * (1.0 - cos * cos).max(0.0).sqrt() / cos) + spare);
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
        })
    }

    /// The mitre on the inside of the corner for a section reaching `inner`, followed to `reach`
    /// (or as near it as an arc's centre lets it).
    fn mitre(&self, inner: f64, mut reach: f64) -> Option<Mitre> {
        let [before, after] = &self.sides;
        let (mut i, mut j) = (0, 0);
        let (mut p, mut level) = (Vec2::ZERO, 0.0);
        let mut pieces = Vec::new();
        for _ in 0..before.len() + after.len() {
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
            // where the feet stand opposite.
            let over = |s: &Step, o: &Step| {
                let level = s.level_over_end(o);
                (s.to + s.normals()[1] * level, level, false)
            };
            let mut ends = vec![over(a, b), over(b, a)];
            ends.extend(both_at(a, b, reach).into_iter().map(|q| (q, reach, true)));
            ends.extend(opposite(a, b).into_iter().map(|(q, l)| (q, l, true)));
            let slack = 1e-9 * (1.0 + a.length.min(b.length) + reach);
            let (from_a, from_b) = (a.along(p), b.along(p));
            // The first of them the mitre comes to, going away from the corner on both sides.
            let (q, l, last) = ends
                .into_iter()
                .filter(|(q, l, _)| {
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
                })
                .min_by(|x, y| {
                    (a.along(x.0) + b.along(x.0)).total_cmp(&(a.along(y.0) + b.along(y.0)))
                })?;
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
            let (over_a, over_b) = (i == before.len(), j == after.len());
            if last || over_a || over_b || level > inner + slack {
                // a side that goes on in a way not known here
                let unknown = (over_a && !self.whole[0]) || (over_b && !self.whole[1]);
                if unknown && !last && level <= inner + slack {
                    return None;
                }
                return Some(Mitre {
                    pieces,
                    end: p,
                    level,
                    feet,
                    reach: reach.max(level),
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
        // up to the reach 7 + 0.351, back to the corner, and round the lead.
        let (top, spare) = (7.351, 0.351);
        let cut = c.cut(CornerSide::After, &reach(7.0, 0.0), 0.0).unwrap();
        let below = 10.0 * 5.0 - 1000.0 / 60.0;
        // The outer part: spare x 2 spare square to the line, less the triangle over the plane at
        // 45 degrees.
        let (lead, outer) = (spare + spare, spare);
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
}
