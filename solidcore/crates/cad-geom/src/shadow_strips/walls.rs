//! The area of a wall, a face that runs along the view, from which there is no way out along the
//! view either way.
//!
//! The wall is walked from end to end as seen from above: by distance along a plane, by angle
//! round a cylinder. Just off its surface, the highest face over a place and the lowest one under
//! it bound the heights that are stuck both ways.

use std::collections::BTreeSet;
use std::f64::consts::{PI, TAU};

use cad_values::Vec3;

use super::seen::{Edge, Seen, holds};
use super::strips::{Covered, SAME_LIMIT};
use super::{Halt, Patch, Poll, Shape, Tolerances, View, around};
use crate::det;
use crate::vec_geom::{EPS, Vec3Geom as _};

/// How many of a blocker's outline errors off the wall it is looked up. Closer, a blocker that
/// ends at the wall could be missed.
pub(super) const OFF: f64 = 3.0;

/// A stretch of wall no longer than this is not divided.
const SHORT: f64 = 0.05;

/// Whether a face of this shape runs along `up`, within `angle` radians: a plane whose normal
/// is square to it, or a cylinder whose axis runs along it.
pub(super) fn is_wall(shape: &Shape, up: Vec3, angle: f64) -> bool {
    let Some(up) = up.normalized() else {
        return false;
    };
    match shape {
        Shape::Plane { normal } => normal
            .normalized()
            .is_some_and(|n| n.dot(up).abs() <= angle),
        Shape::Cylinder { axis, .. } => axis
            .normalized()
            .is_some_and(|a| a.cross(up).len() <= angle),
        Shape::Box => false,
    }
}

/// The area of `wall` that is stuck: under one of `above` and over one of `below`. `above` holds
/// the regions of the wall's own solid that face down and all regions of other solids, `below`
/// the same with up, and both hold every box. All of them are seen in `view`.
///
/// A wall that can't be read, one with a place its outline crosses an odd number of times, or
/// one whose outline holds no area comes back `open`.
///
/// # Errors
///
/// [`Halt`] when the poll says so.
pub(super) fn stuck(
    wall: &Patch,
    view: &View,
    above: &[&Seen],
    below: &[&Seen],
    tol: &Tolerances,
    poll: &mut Poll<'_>,
) -> Result<Covered, Halt> {
    stuck_by(wall, view, [above, below], tol, poll, Band::may_need)
}

/// [`stuck`], of each blocker looking only at the edges that `keep` keeps.
fn stuck_by(
    wall: &Patch,
    view: &View,
    [above, below]: [&[&Seen]; 2],
    tol: &Tolerances,
    poll: &mut Poll<'_>,
    keep: fn(&Band, &Edge) -> bool,
) -> Result<Covered, Halt> {
    let mut out = Covered::default();
    let Some(wall) = Wall::of(wall, view, tol) else {
        out.open = true;
        return Ok(out);
    };
    let mut near = wall.near(view.up, above, below, tol.height);
    for blocker in &mut near {
        let edges = &blocker.seen.edges;
        poll.tick(count(edges.len()))?;
        let band = wall.band(blocker.off);
        blocker.edges = edges.iter().copied().filter(|e| keep(&band, e)).collect();
    }
    let limits = wall.limits(&near, poll)?;

    // What faces that were read hold, and what any blocker holds.
    let mut known = Tally::default();
    let mut any = Tally::default();
    for pair in limits.windows(2) {
        let &[left, right] = pair else { continue };
        let middle = 0.5 * (left + right);
        poll.tick(count(wall.edges.len()))?;
        let own: Vec<Edge> = wall
            .edges
            .iter()
            .copied()
            .filter(|[a, b]| (a[0] > middle) != (b[0] > middle))
            .collect();
        if own.is_empty() {
            continue;
        }
        let mut over = Vec::new();
        for blocker in &near {
            let at = wall.course.beside(middle, blocker.off);
            let seen = blocker.seen;
            if !((seen.min[0]..=seen.max[0]).contains(&at[0])
                && (seen.min[1]..=seen.max[1]).contains(&at[1]))
            {
                poll.tick(1)?;
                continue;
            }
            poll.tick(count(blocker.edges.len()))?;
            if holds(&blocker.edges, at) {
                over.push(blocker);
            }
        }

        let sloping = own
            .iter()
            .any(|&e| (height_at(e, right) - height_at(e, left)).abs() > SAME_LIMIT)
            || over.iter().any(|b| !b.level);
        let long = (right - left) * wall.course.scale() > SHORT;
        out.sloped |= sloping;
        let parts = if sloping && long { tol.steps.max(1) } else { 1 };
        let width = (right - left) / parts as f64;
        for part in 0..parts {
            let from = left + width * part as f64;
            let at = from + 0.5 * width;
            poll.tick(count(own.len() + over.len()))?;
            let mut heights: Vec<f64> = own.iter().map(|&e| height_at(e, at)).collect();
            heights.sort_by(f64::total_cmp);
            let (spans, alone) = heights.as_chunks::<2>();
            out.open |= !alone.is_empty();

            let found: Vec<Found> = over
                .iter()
                .map(|b| b.found(view, wall.course.beside(at, b.off)))
                .collect();
            let read: Vec<Found> = found.iter().copied().filter(|f| f.face.is_some()).collect();
            let run = [from, from + width];
            for &[low, high] in spans {
                out.total += wall.course.scale() * width * (high - low);
            }
            known.add(run, spans, &read, &wall.course, tol.height);
            any.add(run, spans, &found, &wall.course, tol.height);
        }
    }

    out.open |= out.total.is_nan() || out.total <= 0.0;
    for run in known.counted(&wall.course, tol.overlap) {
        out.blocked += run.area;
        out.by.extend(run.by);
        if let Some((area, at, height)) = run.widest
            && out.widest.is_none_or(|(widest, _)| area > widest)
        {
            out.widest = Some((area, wall.course.on_surface(at, height)));
        }
    }
    let any: f64 = any
        .counted(&wall.course, tol.overlap)
        .iter()
        .map(|run| run.area)
        .sum();
    out.unsure = (any - out.blocked).max(0.0);
    Ok(out)
}

/// The rectangle of the picture the wall's surface lies in: the line or circle it is walked
/// along, from which every blocker is looked up no further than its offset. `None` when the
/// wall can't be used.
pub(super) fn footprint(wall: &Patch, view: &View, tol: &Tolerances) -> Option<[[f64; 2]; 2]> {
    let (min, max) = Wall::of(wall, view, tol)?.reach(0.0);
    Some([min, max])
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The height of an edge of the wall at a position it runs across.
fn height_at([a, b]: Edge, at: f64) -> f64 {
    a[1] + (b[1] - a[1]) * (at - a[0]) / (b[0] - a[0])
}

/// How a wall runs: what a position along it means.
enum Course {
    /// A plane. The position is the distance along `along`, and `out` is its normal, level.
    Straight {
        along: Vec3,
        out: Vec3,
        /// How far along `out` the outermost corner lies.
        offset: f64,
        up: Vec3,
        /// `along` and `out` in the picture.
        seen: [[f64; 2]; 2],
    },
    /// A cylinder. The position is the angle round the axis, from the picture's x.
    Round {
        /// Where the axis, as it lies at the wall's mid height, meets height 0.
        foot: Vec3,
        /// The axis in the picture.
        centre: [f64; 2],
        radius: f64,
        outward: f64,
        view: View,
    },
}

impl Course {
    /// The point of the picture `off` the surface, out of the material, at a position.
    fn beside(&self, at: f64, off: f64) -> [f64; 2] {
        match *self {
            Course::Straight {
                offset,
                seen: [along, out],
                ..
            } => {
                let far = offset + off;
                [along[0] * at + out[0] * far, along[1] * at + out[1] * far]
            }
            Course::Round {
                centre,
                radius,
                outward,
                ..
            } => {
                let radius = radius_off(radius, outward, off);
                let (sin, cos) = det::sin_cos(at);
                [centre[0] + radius * cos, centre[1] + radius * sin]
            }
        }
    }

    /// The point of the wall at a position and a height.
    fn on_surface(&self, at: f64, height: f64) -> Vec3 {
        match *self {
            Course::Straight {
                along,
                out,
                offset,
                up,
                ..
            } => along * at + out * offset + up * height,
            Course::Round {
                foot, radius, view, ..
            } => {
                let (sin, cos) = det::sin_cos(at);
                foot + (view.x * cos + view.y * sin) * radius + view.up * height
            }
        }
    }

    /// The length of wall to one unit of position.
    fn scale(&self) -> f64 {
        match *self {
            Course::Straight { .. } => 1.0,
            Course::Round { radius, .. } => radius,
        }
    }

    /// Adds the positions at which the line or circle `off` the wall crosses an edge of the
    /// picture.
    fn crossings(&self, [a, b]: Edge, off: f64, found: &mut Vec<f64>) {
        match *self {
            Course::Straight {
                offset,
                seen: [along, out],
                ..
            } => {
                let beyond = |p: [f64; 2]| p[0] * out[0] + p[1] * out[1] - (offset + off);
                let (at_a, at_b) = (beyond(a), beyond(b));
                if (at_a > 0.0) != (at_b > 0.0) {
                    let t = at_a / (at_a - at_b);
                    let x = a[0] + (b[0] - a[0]) * t;
                    let y = a[1] + (b[1] - a[1]) * t;
                    found.push(x * along[0] + y * along[1]);
                }
            }
            Course::Round {
                centre,
                radius,
                outward,
                ..
            } => {
                let radius = radius_off(radius, outward, off);
                let from = [a[0] - centre[0], a[1] - centre[1]];
                let to = [b[0] - centre[0], b[1] - centre[1]];
                // Each corner is inside or outside by itself, so the two edges that meet at
                // one on the circle cannot both leave the crossing to the other.
                let inside = |p: [f64; 2]| p[0] * p[0] + p[1] * p[1] < radius * radius;
                let (from_in, to_in) = (inside(from), inside(to));
                if from_in && to_in {
                    return;
                }
                let run = [b[0] - a[0], b[1] - a[1]];
                // |from + t run| = radius.
                let square = run[0] * run[0] + run[1] * run[1];
                if square <= 0.0 {
                    return;
                }
                let half = from[0] * run[0] + from[1] * run[1];
                let rest = from[0] * from[0] + from[1] * from[1] - radius * radius;
                let under = half * half - square * rest;
                let root = det::sqrt(under.max(0.0));
                let (enters, leaves) = ((-half - root) / square, (-half + root) / square);
                // With both ends outside it goes in and out again, if it comes near enough.
                let dips = under > 0.0 && (0.0..=1.0).contains(&(-half / square));
                let crossed = match (from_in, to_in) {
                    (true, _) => [Some(leaves), None],
                    (_, true) => [Some(enters), None],
                    _ => [dips.then_some(enters), dips.then_some(leaves)],
                };
                for t in crossed.into_iter().flatten() {
                    let t = t.clamp(0.0, 1.0);
                    found.push(det::atan2(from[1] + run[1] * t, from[0] + run[0] * t));
                }
            }
        }
    }
}

/// The radius of the circle `off` a round wall of this radius; never less than half of it.
fn radius_off(radius: f64, outward: f64, off: f64) -> f64 {
    (radius + outward * off).max(0.5 * radius)
}

/// A wall, read.
struct Wall {
    course: Course,
    /// Its outline, as `[position, height]`. Round the axis, the copies one turn to each side
    /// are there too.
    edges: Vec<Edge>,
    /// The positions it lies between.
    from: f64,
    to: f64,
    /// The heights it lies between.
    low: f64,
    high: f64,
    /// The line error of its outline.
    error: f64,
}

impl Wall {
    /// `None` when the wall, the view or a tolerance can't be used.
    fn of(patch: &Patch, view: &View, tol: &Tolerances) -> Option<Wall> {
        let finite = view.is_finite()
            && patch.is_finite()
            && [tol.angle, tol.height, tol.overlap]
                .iter()
                .all(|t| t.is_finite());
        let short = patch.rings.is_empty() || patch.rings.iter().any(|ring| ring.len() < 2);
        if !finite || short || patch.error < 0.0 || !is_wall(&patch.shape, view.up, tol.angle) {
            return None;
        }
        let up = view.up;
        let see = |p: Vec3| [p.dot(view.x), p.dot(view.y)];
        let corners = || patch.rings.iter().flatten();
        let (low, high) = corners()
            .map(|p| p.dot(up))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), h| {
                (low.min(h), high.max(h))
            });
        let ends = || patch.rings.iter().flat_map(|ring| around(ring));

        let (course, edges, from, to) = match patch.shape {
            Shape::Plane { normal } => {
                let out = (normal - up * normal.dot(up)).normalized()?;
                let along = up.cross(out);
                // From the outermost corner, so that no corner is beyond the line off the wall.
                let offset = corners()
                    .map(|p| p.dot(out))
                    .fold(f64::NEG_INFINITY, f64::max);
                let edges: Vec<Edge> = ends()
                    .map(|(a, b)| [[a.dot(along), a.dot(up)], [b.dot(along), b.dot(up)]])
                    .collect();
                let (from, to) = corners()
                    .map(|p| p.dot(along))
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(from, to), s| {
                        (from.min(s), to.max(s))
                    });
                let course = Course::Straight {
                    along,
                    out,
                    offset,
                    up,
                    seen: [see(along), see(out)],
                };
                (course, edges, from, to)
            }
            Shape::Cylinder {
                origin,
                axis,
                radius,
                outward,
            } => {
                if radius <= EPS || outward.abs() != 1.0 {
                    return None;
                }
                // The point of the axis at the wall's mid height: a leaning axis named by a
                // point far along it would otherwise be placed to the side of the wall.
                let axis = axis.normalized()?;
                let along = (0.5 * (low + high) - origin.dot(up)) / axis.dot(up);
                let origin = origin + axis * along;
                let angle =
                    |p: Vec3| det::atan2((p - origin).dot(view.y), (p - origin).dot(view.x));
                let mut edges = Vec::new();
                for (a, b) in ends() {
                    // An edge turns the short way from its one corner to the other.
                    let start = angle(*a);
                    let mut turn = angle(*b) - start;
                    if turn > PI {
                        turn -= TAU;
                    } else if turn <= -PI {
                        turn += TAU;
                    }
                    for shift in [-TAU, 0.0, TAU] {
                        let (s, t) = (start + shift, start + turn + shift);
                        if s.max(t) > -PI && s.min(t) < PI {
                            edges.push([[s, a.dot(up)], [t, b.dot(up)]]);
                        }
                    }
                }
                let course = Course::Round {
                    foot: origin - up * origin.dot(up),
                    centre: see(origin),
                    radius,
                    outward,
                    view: *view,
                };
                (course, edges, -PI, PI)
            }
            Shape::Box => return None,
        };
        Some(Wall {
            course,
            edges,
            from,
            to,
            low,
            high,
            error: patch.error,
        })
    }

    /// The blockers that reach high or low enough and come close enough to matter.
    fn near<'a>(
        &self,
        up: Vec3,
        above: &[&'a Seen],
        below: &[&'a Seen],
        height: f64,
    ) -> Vec<Near<'a>> {
        let blockers = above
            .iter()
            .map(|&seen| (seen, true))
            .chain(below.iter().map(|&seen| (seen, false)));
        blockers
            .filter_map(|(seen, above)| {
                let reaches = if above {
                    seen.high > self.low + height
                } else {
                    seen.low < self.high - height
                };
                let boxed = matches!(seen.shape, Shape::Box);
                let error = if boxed { self.error } else { seen.error };
                let off = OFF * error.max(0.0);
                let (min, max) = self.reach(off);
                let close = seen.min[0] <= max[0]
                    && min[0] <= seen.max[0]
                    && seen.min[1] <= max[1]
                    && min[1] <= seen.max[1];
                let level = match seen.shape {
                    Shape::Plane { normal } => normal.cross(up).len() <= SAME_LIMIT,
                    Shape::Cylinder { .. } => false,
                    Shape::Box => true,
                };
                (reaches && close).then_some(Near {
                    seen,
                    up: above,
                    off,
                    level,
                    edges: Vec::new(),
                })
            })
            .collect()
    }

    /// The corners of a rectangle of the picture that holds the line or circle `off` the wall.
    fn reach(&self, off: f64) -> ([f64; 2], [f64; 2]) {
        let (a, b) = match self.course {
            Course::Straight { .. } => (
                self.course.beside(self.from, off),
                self.course.beside(self.to, off),
            ),
            Course::Round {
                centre,
                radius,
                outward,
                ..
            } => {
                let r = radius_off(radius, outward, off);
                (
                    [centre[0] - r, centre[1] - r],
                    [centre[0] + r, centre[1] + r],
                )
            }
        };
        (
            [a[0].min(b[0]), a[1].min(b[1])],
            [a[0].max(b[0]), a[1].max(b[1])],
        )
    }

    /// Where the line or circle `off` the wall runs.
    fn band(&self, off: f64) -> Band {
        let (min, max) = self.reach(off);
        let bend = match self.course {
            Course::Straight { .. } => 0.0,
            Course::Round {
                radius, outward, ..
            } => 1.0 / radius_off(radius, outward, off),
        };
        Band { min, max, bend }
    }

    /// The positions that bound the stretches: the wall's own corners, and where the line off
    /// it crosses a blocker's outline.
    fn limits(&self, near: &[Near<'_>], poll: &mut Poll<'_>) -> Result<Vec<f64>, Halt> {
        let mut limits = vec![self.from, self.to];
        limits.extend(self.edges.iter().flatten().map(|p| p[0]));
        for blocker in near {
            for &edge in &blocker.edges {
                poll.tick(1)?;
                self.course.crossings(edge, blocker.off, &mut limits);
            }
        }
        limits.retain(|at| (self.from..=self.to).contains(at));
        limits.sort_by(f64::total_cmp);
        limits.dedup_by(|a, b| (*a - *b).abs() < SAME_LIMIT);
        Ok(limits)
    }
}

/// Where a wall's line or circle runs in the picture.
struct Band {
    min: [f64; 2],
    max: [f64; 2],
    /// One over the circle's radius; 0 for a line.
    bend: f64,
}

impl Band {
    /// Whether an edge may cross the line, or lie beyond one of its points in y, where
    /// [`holds`] counts it. An edge past either end in x does neither, nor does one short of
    /// the line in y. One that is dropped must change no bit of the result, so an edge is
    /// kept unless it is clear of the line by far more than rounding, which grows with the
    /// coordinates, and with their square where an edge is met with a circle.
    fn may_need(&self, [a, b]: &Edge) -> bool {
        let size: f64 = [a, b, &self.min, &self.max]
            .into_iter()
            .flatten()
            .map(|c| c.abs())
            .sum();
        let clear = 1e-6 * (1.0 + size) + 1e-14 * size * size * self.bend;
        let dropped = a[0].max(b[0]) < self.min[0] - clear
            || a[0].min(b[0]) > self.max[0] + clear
            || a[1].max(b[1]) < self.min[1] - clear;
        !dropped
    }
}

/// A blocker that may matter to a wall.
struct Near<'a> {
    seen: &'a Seen,
    /// It may block the way up; the other way if not.
    up: bool,
    /// How far off the wall it is looked up.
    off: f64,
    /// Its height is the same everywhere.
    level: bool,
    /// The edges of its outline that this wall has to look at.
    edges: Vec<Edge>,
}

impl Near<'_> {
    /// How it stands over a point of the picture that it holds.
    fn found(&self, view: &View, at: [f64; 2]) -> Found {
        // A box is in the way from its bottom to its top.
        let boxed = matches!(self.seen.shape, Shape::Box);
        let height = match (boxed, self.up) {
            (false, _) => self.seen.height(view, at),
            (true, true) => self.seen.high,
            (true, false) => self.seen.low,
        };
        Found {
            up: self.up,
            height,
            face: (!boxed).then_some(self.seen.face),
        }
    }
}

/// A blocker at one place along the wall.
#[derive(Clone, Copy)]
struct Found {
    up: bool,
    height: f64,
    /// `None` for a box.
    face: Option<usize>,
}

/// Stuck wall without a break along it.
struct Run {
    from: f64,
    to: f64,
    area: f64,
    /// The faces that block some of it.
    by: BTreeSet<usize>,
    /// The largest single piece: its area, and the position and height of its middle.
    widest: Option<(f64, f64, f64)>,
}

/// The stuck wall found so far, in runs from one end to the other.
#[derive(Default)]
struct Tally(Vec<Run>);

impl Tally {
    /// Adds what is stuck of one part of a stretch: of each span of wall there, what lies under
    /// the highest blocker above and over the lowest below.
    fn add(
        &mut self,
        [from, to]: [f64; 2],
        spans: &[[f64; 2]],
        found: &[Found],
        course: &Course,
        height: f64,
    ) {
        let heights = |up: bool| found.iter().filter(move |f| f.up == up).map(|f| f.height);
        let up_to = heights(true).fold(f64::NEG_INFINITY, f64::max);
        let down_to = heights(false).fold(f64::INFINITY, f64::min);
        for &[low, high] in spans {
            let (low, high) = (low.max(down_to), high.min(up_to));
            if high - low <= height {
                continue;
            }
            let area = course.scale() * (to - from) * (high - low);
            if self.0.last().is_none_or(|run| from - run.to > SAME_LIMIT) {
                self.0.push(Run {
                    from,
                    to,
                    area: 0.0,
                    by: BTreeSet::new(),
                    widest: None,
                });
            }
            let Some(run) = self.0.last_mut() else {
                continue;
            };
            run.to = to;
            run.area += area;
            let blocks = |f: &&Found| {
                if f.up {
                    f.height - low > height
                } else {
                    high - f.height > height
                }
            };
            run.by
                .extend(found.iter().filter(blocks).filter_map(|f| f.face));
            if run.widest.is_none_or(|(widest, ..)| area > widest) {
                run.widest = Some((area, 0.5 * (from + to), 0.5 * (low + high)));
            }
        }
    }

    /// The runs longer along the wall than `overlap`. Round a whole turn, the last one goes on
    /// into the first.
    fn counted(mut self, course: &Course, overlap: f64) -> Vec<Run> {
        let mut wrapped = 0.0;
        if matches!(course, Course::Round { .. })
            && let [first, .., last] = self.0.as_slice()
            && first.from + PI <= SAME_LIMIT
            && PI - last.to <= SAME_LIMIT
            && let Some(last) = self.0.pop()
            && let Some(first) = self.0.first_mut()
        {
            wrapped = last.to - last.from;
            first.area += last.area;
            first.by.extend(last.by);
            if let Some(piece) = last.widest
                && first.widest.is_none_or(|(widest, ..)| piece.0 > widest)
            {
                first.widest = Some(piece);
            }
        }
        let mut first = true;
        self.0.retain(|run| {
            let joined = if std::mem::take(&mut first) {
                wrapped
            } else {
                0.0
            };
            course.scale() * (run.to - run.from + joined) > overlap
        });
        self.0
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::BTreeSet;
    use std::f64::consts::{PI, TAU};

    use cad_values::Vec3;

    use super::super::seen::{Edge, Seen};
    use super::super::strips::Covered;
    use super::super::strips::tests::{
        SAG, arc, arc_within, cylinder, flat, near, rect, tolerances, v,
    };
    use super::super::{Halt, Patch, Poll, Shape, Tolerances, View};
    use super::{Band, Course, is_wall, stuck, stuck_by};
    use crate::det;
    use crate::random_shapes::Rng;
    use crate::vec_geom::Vec3Geom as _;

    /// A patch as a caller gives it, its outline no surer than [`SAG`].
    pub(in super::super) fn read(patch: Patch) -> Patch {
        Patch {
            error: SAG,
            ..patch
        }
    }

    /// The wall x = 10 with these corners as (y, z), the material at smaller x.
    pub(in super::super) fn wall(corners: &[(f64, f64)]) -> Patch {
        let corners: Vec<Vec3> = corners.iter().map(|&(y, z)| v(10.0, y, z)).collect();
        read(flat(v(1.0, 0.0, 0.0), &corners))
    }

    /// A rectangle of the wall x = 10.
    pub(in super::super) fn upright_wall(y0: f64, y1: f64, z0: f64, z1: f64) -> Patch {
        wall(&[(y0, z0), (y1, z0), (y1, z1), (y0, z1)])
    }

    /// A level face in front of that wall, over x 10 to 40.
    pub(in super::super) fn shelf(face: usize, z: f64, y0: f64, y1: f64, up: bool) -> Patch {
        read(Patch {
            face,
            ..rect(z, 10.0, 40.0, y0, y1, up)
        })
    }

    fn boxed(patch: Patch) -> Patch {
        Patch {
            shape: Shape::Box,
            ..patch
        }
    }

    /// The blockers above and below, chosen as a caller does: of the wall's own solid what
    /// faces down and what faces up, of other solids and of boxes everything in both.
    fn around(wall: &Patch, patches: &[Patch], view: &View) -> (Vec<Seen>, Vec<Seen>) {
        let (mut above, mut below) = (Vec::new(), Vec::new());
        for patch in patches {
            for side in [1.0, -1.0] {
                let both = patch.solid != wall.solid || matches!(patch.shape, Shape::Box);
                let seen = || Seen::new(patch, view, side).unwrap();
                if both || side < 0.0 {
                    above.extend(seen());
                }
                if both || side > 0.0 {
                    below.extend(seen());
                }
            }
        }
        (above, below)
    }

    fn poll_stuck(
        wall: &Patch,
        patches: &[Patch],
        view: &View,
        tol: &Tolerances,
        poll: &mut Poll<'_>,
    ) -> Result<Covered, Halt> {
        let (above, below) = around(wall, patches, view);
        let above: Vec<&Seen> = above.iter().collect();
        let below: Vec<&Seen> = below.iter().collect();
        stuck(wall, view, &above, &below, tol, poll)
    }

    fn with(wall: &Patch, patches: &[Patch], view: &View, tol: &Tolerances) -> Covered {
        let stopped = || false;
        let mut poll = Poll::new(&stopped, None);
        poll_stuck(wall, patches, view, tol, &mut poll).unwrap()
    }

    fn measure(wall: &Patch, patches: &[Patch]) -> Covered {
        with(wall, patches, &upright(), &tolerances())
    }

    fn upright() -> View {
        View::along(v(0.0, 0.0, 1.0)).unwrap()
    }

    /// The view down Z with the angle of a round wall measured from X, so that it turns over
    /// at 180°.
    fn square_on() -> View {
        View {
            up: v(0.0, 0.0, 1.0),
            x: v(1.0, 0.0, 0.0),
            y: v(0.0, 1.0, 0.0),
        }
    }

    /// A full circle about the Z axis, no further than `within` from it.
    pub(in super::super) fn circle(radius: f64, z: f64, within: f64) -> Vec<Vec3> {
        let (x, y) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
        arc_within(within, v(0.0, 0.0, z), radius, x, y, 0.0, TAU)
    }

    /// A round wall about the Z axis.
    fn round(radius: f64, outward: f64, rings: Vec<Vec<Vec3>>) -> Patch {
        cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), radius, outward, rings)
    }

    fn disc(face: usize, radius: f64, z: f64, up: bool, within: f64) -> Patch {
        let normal = v(0.0, 0.0, if up { 1.0 } else { -1.0 });
        Patch {
            face,
            error: within,
            ..flat(normal, &circle(radius, z, within))
        }
    }

    #[test]
    fn a_wall_under_a_roof_and_over_a_floor_is_stuck() {
        let wall = upright_wall(0.0, 30.0, 10.0, 20.0);
        let patches = [
            shelf(1, 20.0, 0.0, 30.0, false),
            shelf(2, 10.0, 0.0, 30.0, true),
        ];
        let got = measure(&wall, &patches);
        // 30 × 10, all of it.
        near(got.total, 300.0, 1e-6);
        near(got.blocked, 300.0, 1e-6);
        near(got.unsure, 0.0, 0.0);
        assert_eq!(got.by, BTreeSet::from([1, 2]));
        assert!(!got.open);
    }

    #[test]
    fn a_wall_open_above_is_free() {
        let wall = upright_wall(0.0, 30.0, 10.0, 20.0);
        let got = measure(&wall, &[shelf(2, 10.0, 0.0, 30.0, true)]);
        near(got.total, 300.0, 1e-6);
        near(got.blocked, 0.0, 0.0);
        assert!(got.by.is_empty() && got.widest.is_none() && !got.open);
    }

    #[test]
    fn only_the_strip_under_a_lug_is_stuck() {
        let wall = upright_wall(0.0, 30.0, 10.0, 20.0);
        let patches = [
            shelf(7, 20.0, 5.0, 5.5, false),
            shelf(3, 10.0, 0.0, 30.0, true),
        ];
        let got = measure(&wall, &patches);
        // 0.5 × 10, its middle at y 5.25, half way up.
        near(got.blocked, 5.0, 1e-6);
        assert_eq!(got.by, BTreeSet::from([3, 7]));
        let (area, at) = got.widest.unwrap();
        near(area, 5.0, 1e-6);
        assert!(at.dist(v(10.0, 5.25, 15.0)) < 1e-9, "{at:?}");
    }

    #[test]
    fn a_closed_round_cavity_wall_is_stuck_at_coarse_outlines() {
        for within in [1e-3, 1e-2] {
            // One loop: round the floor, up the seam, back round the top and down again.
            let mut ring = circle(12.0, 0.0, within);
            ring.extend(circle(12.0, 30.0, within).into_iter().rev());
            let wall = Patch {
                error: within,
                ..round(12.0, -1.0, vec![ring])
            };
            let patches = [
                disc(1, 12.0, 0.0, true, within),
                disc(2, 12.0, 30.0, false, within),
            ];
            let got = measure(&wall, &patches);
            // 2π × 12 × 30.
            near(got.total, 2261.947, 0.5);
            near(got.blocked, 2261.947, 0.5);
            assert!(!got.open);
        }
    }

    #[test]
    fn a_wall_partly_under_a_slanted_roof() {
        let wall = upright_wall(0.0, 10.0, 0.0, 10.0);
        // It rises 10 over y 0 to 10, from `low`.
        let scene = |low: f64| {
            let roof = read(flat(
                v(0.0, 1.0, -1.0),
                &[
                    v(10.0, 0.0, low),
                    v(40.0, 0.0, low),
                    v(40.0, 10.0, low + 10.0),
                    v(10.0, 10.0, low + 10.0),
                ],
            ));
            [roof, shelf(2, 0.0, 0.0, 10.0, true)]
        };
        let stepped = |low: f64, steps: usize| {
            let tol = Tolerances {
                steps,
                ..tolerances()
            };
            with(&wall, &scene(low), &upright(), &tol).blocked
        };
        // The height 5 + y up to y = 5, then 10: 37.5 + 50.
        near(stepped(5.0, 16), 87.5, 0.1);
        // 4 + y up to y = 6, then 10: 42 + 40.
        near(stepped(4.0, 4), 82.0, 1.0);
        // One part, read at y = 5 where the roof is at 10: all 10 × 10. None is taken as one.
        near(stepped(5.0, 1), 100.0, 1e-6);
        near(stepped(5.0, 0), 100.0, 1e-6);
    }

    #[test]
    fn a_three_cornered_wall_keeps_its_shape() {
        let wall = wall(&[(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)]);
        let patches = [
            shelf(1, 6.0, 0.0, 5.0, false),
            shelf(2, 0.0, 0.0, 10.0, true),
        ];
        let got = measure(&wall, &patches);
        near(got.total, 50.0, 1e-6);
        // 6 up to y = 4, then 10 - y up to y = 5: 24 + 5.5.
        near(got.blocked, 29.5, 0.05);
    }

    #[test]
    fn a_window_in_a_wall_is_not_wall() {
        let mut wall = upright_wall(0.0, 10.0, 0.0, 10.0);
        let window = upright_wall(3.0, 7.0, 3.0, 7.0).rings;
        wall.rings.extend(window);
        let patches = [
            shelf(1, 10.0, 0.0, 10.0, false),
            shelf(2, 0.0, 0.0, 10.0, true),
        ];
        let got = measure(&wall, &patches);
        // 100 less 16.
        near(got.total, 84.0, 1e-6);
        near(got.blocked, 84.0, 1e-6);
    }

    #[test]
    fn a_box_beside_a_wall_is_unsure_from_end_to_end() {
        let wall = upright_wall(0.0, 10.0, 0.0, 10.0);
        let corners = |z: f64| {
            [
                v(10.0, 0.0, z),
                v(20.0, 0.0, z),
                v(20.0, 10.0, z),
                v(10.0, 10.0, z),
            ]
            .to_vec()
        };
        let beside = read(Patch {
            shape: Shape::Box,
            rings: vec![corners(4.0), corners(6.0)],
            ..shelf(9, 4.0, 0.0, 10.0, true)
        });
        // Stuck inside the box's own height, 2 × 10.
        let got = measure(&wall, std::slice::from_ref(&beside));
        near(got.unsure, 20.0, 1e-6);
        near(got.blocked, 0.0, 0.0);
        // With a floor, from the floor to the box's top, 6 × 10.
        let got = measure(&wall, &[beside, shelf(2, 0.0, 0.0, 10.0, true)]);
        near(got.unsure, 60.0, 1e-6);
        near(got.blocked, 0.0, 0.0);
        assert!(got.by.is_empty() && got.widest.is_none());
    }

    #[test]
    fn a_wall_pressed_against_another_solid_is_stuck() {
        let wall = upright_wall(0.0, 10.0, 0.0, 10.0);
        let other = |face: usize, z: f64, up: bool| {
            read(Patch {
                face,
                solid: 1,
                ..rect(z, 10.0, 20.0, 0.0, 10.0, up)
            })
        };
        let got = measure(&wall, &[other(1, 0.0, false), other(2, 10.0, true)]);
        near(got.blocked, 100.0, 1e-6);
        assert_eq!(got.by, BTreeSet::from([1, 2]));
    }

    #[test]
    fn a_box_over_a_wall_is_unsure() {
        let wall = upright_wall(0.0, 30.0, 10.0, 20.0);
        let mut over = boxed(shelf(1, 20.0, 0.0, 30.0, false));
        let top = shelf(1, 25.0, 0.0, 30.0, false).rings;
        over.rings.extend(top);
        let floor = shelf(2, 10.0, 0.0, 30.0, true);
        let got = measure(&wall, &[over.clone(), floor]);
        near(got.blocked, 0.0, 0.0);
        near(got.unsure, 300.0, 1e-6);
        // Without the floor the way down is open.
        let got = measure(&wall, &[over]);
        near(got.blocked, 0.0, 0.0);
        near(got.unsure, 0.0, 0.0);
    }

    #[test]
    fn a_wall_is_told_by_the_angle() {
        let up = v(0.0, 0.0, 1.0);
        for (lean, wanted) in [(0.0, true), (0.5e-6, true), (-0.5e-6, true), (2e-6, false)] {
            let (sin, cos) = det::sin_cos(lean);
            let plane = Shape::Plane {
                normal: v(cos, 0.0, sin) * 3.0,
            };
            assert_eq!(is_wall(&plane, up * 2.0, 1e-6), wanted, "plane {lean}");
            for along in [1.0, -1.0] {
                let round = Shape::Cylinder {
                    origin: v(0.0, 0.0, 0.0),
                    axis: v(sin, 0.0, cos) * along,
                    radius: 4.0,
                    outward: 1.0,
                };
                assert_eq!(is_wall(&round, up, 1e-6), wanted, "cylinder {lean}");
            }
        }
        assert!(!is_wall(&Shape::Box, up, 1e-6));
    }

    #[test]
    fn a_round_wall_over_the_turn_of_the_angle_is_whole() {
        // 150° to 210°: across the angle ±π.
        let (x, y) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
        let (from, to) = (PI - PI / 6.0, PI + PI / 6.0);
        let mut ring = arc(v(0.0, 0.0, 0.0), 10.0, x, y, from, to);
        ring.extend(arc(v(0.0, 0.0, 10.0), 10.0, x, y, to, from));
        let wall = round(10.0, -1.0, vec![ring]);
        let patches = [
            disc(1, 10.0, 0.0, true, SAG),
            disc(2, 10.0, 10.0, false, SAG),
        ];
        let got = with(&wall, &patches, &square_on(), &tolerances());
        // 10 × π/3 × 10.
        near(got.total, 104.7198, 1e-4);
        near(got.blocked, 104.7198, 1e-4);
        let (_, at) = got.widest.unwrap();
        near(at.x * at.x + at.y * at.y, 100.0, 1e-9);
        near(at.z, 5.0, 1e-9);
        assert!(at.x < -8.6, "{at:?}");
    }

    #[test]
    fn a_narrow_blocker_across_the_turn_of_the_angle_counts_whole() {
        let wall = round(
            10.0,
            -1.0,
            vec![circle(10.0, 0.0, SAG), circle(10.0, 10.0, SAG)],
        );
        // 0.003 wide about the angle ±π: each half alone is under `overlap`.
        let lid = read(rect(10.0, -12.0, -8.0, -0.0015, 0.0015, false));
        let patches = [disc(1, 10.0, 0.0, true, SAG), lid];
        let got = with(&wall, &patches, &square_on(), &tolerances());
        // Looked up at the radius 9.997, measured at 10, 10 high.
        near(got.blocked, 2.0 * det::asin(0.0015 / 9.997) * 100.0, 1e-6);
    }

    #[test]
    fn a_hole_outlined_by_two_circles_has_no_seam_to_need() {
        let rings = vec![circle(12.0, 0.0, SAG), circle(12.0, 30.0, SAG)];
        let patches = [
            disc(1, 12.0, 0.0, true, SAG),
            disc(2, 12.0, 30.0, false, SAG),
        ];
        let got = measure(&round(12.0, -1.0, rings), &patches);
        near(got.total, 2261.947, 1e-3);
        near(got.blocked, 2261.947, 1e-3);
        assert!(!got.open);
    }

    #[test]
    fn a_post_looks_outward() {
        let rings = vec![circle(5.0, 0.0, SAG), circle(5.0, 10.0, SAG)];
        let post = round(5.0, 1.0, rings);
        let floor = read(rect(0.0, -20.0, 20.0, -20.0, 20.0, true));
        let roof = |x0: f64| read(rect(10.0, x0, 20.0, -20.0, 20.0, false));
        // 2π × 5 × 10.
        near(
            measure(&post, &[floor.clone(), roof(-20.0)]).blocked,
            314.159,
            1e-3,
        );
        // The roof over x > 0 only: from -π/2 to π/2, half of it.
        near(
            measure(&post, &[floor.clone(), roof(0.0)]).blocked,
            157.080,
            1e-3,
        );
        // A cap no wider than the post is not in its way.
        let cap = disc(1, 5.0, 10.0, false, SAG);
        near(measure(&post, &[floor, cap]).blocked, 0.0, 0.0);
    }

    #[test]
    fn a_view_along_another_direction_measures_the_same() {
        // The strip under a lug, and a cavity, with x, y and z moved on to y, z and x.
        let turn = |p: Vec3| v(p.z, p.x, p.y);
        let turned = |mut patch: Patch| {
            for p in patch.rings.iter_mut().flatten() {
                *p = turn(*p);
            }
            match &mut patch.shape {
                Shape::Plane { normal } => *normal = turn(*normal),
                Shape::Cylinder { origin, axis, .. } => {
                    (*origin, *axis) = (turn(*origin), turn(*axis));
                }
                Shape::Box => {}
            }
            patch
        };
        let view = View::along(v(1.0, 0.0, 0.0)).unwrap();
        let wall = turned(upright_wall(0.0, 30.0, 10.0, 20.0));
        let patches = [
            turned(shelf(7, 20.0, 5.0, 5.5, false)),
            turned(shelf(3, 10.0, 0.0, 30.0, true)),
        ];
        let got = with(&wall, &patches, &view, &tolerances());
        near(got.total, 300.0, 1e-6);
        near(got.blocked, 5.0, 1e-6);
        let (_, at) = got.widest.unwrap();
        assert!(at.dist(turn(v(10.0, 5.25, 15.0))) < 1e-9, "{at:?}");

        let rings = vec![circle(12.0, 0.0, SAG), circle(12.0, 30.0, SAG)];
        let wall = turned(round(12.0, -1.0, rings));
        let patches = [
            turned(disc(1, 12.0, 0.0, true, SAG)),
            turned(disc(2, 12.0, 30.0, false, SAG)),
        ];
        let got = with(&wall, &patches, &view, &tolerances());
        near(got.blocked, 2261.947, 1e-3);
    }

    #[test]
    fn narrow_blockers_side_by_side_along_a_wall_count_together() {
        let wall = upright_wall(0.0, 10.0, 0.0, 10.0);
        let wide = 0.0015;
        for in_boxes in [false, true] {
            let lid = |face: usize, from: f64, to: f64| {
                let lid = shelf(face, 10.0, from, to, false);
                if in_boxes { boxed(lid) } else { lid }
            };
            let mut patches: Vec<Patch> = (0..1000)
                .map(|i| {
                    let from = f64::from(i) * wide;
                    lid(i as usize, from, from + wide)
                })
                .collect();
            // Alone and 0.001 wide: too narrow to count.
            patches.push(lid(5000, 8.0, 8.001));
            patches.push(shelf(6000, 0.0, 0.0, 10.0, true));
            let got = measure(&wall, &patches);
            // 1.5 × 10.
            if in_boxes {
                near(got.unsure, 15.0, 1e-6);
                near(got.blocked, 0.0, 0.0);
                assert!(got.by.is_empty());
            } else {
                near(got.blocked, 15.0, 1e-6);
                near(got.unsure, 0.0, 1e-6);
                assert_eq!(got.by, (0..1000).chain([6000]).collect());
            }
        }
    }

    #[test]
    fn a_wall_that_cannot_be_read_is_told() {
        let good = upright_wall(0.0, 10.0, 0.0, 10.0);
        let patches = [
            shelf(1, 10.0, 0.0, 10.0, false),
            shelf(2, 0.0, 0.0, 10.0, true),
        ];
        assert!(!measure(&good, &patches).open);

        let ringed = |rings: Vec<Vec<Vec3>>| Patch {
            rings,
            ..good.clone()
        };
        let shaped = |shape: Shape| Patch {
            shape,
            ..good.clone()
        };
        let mut endless = good.clone();
        endless.rings[0][1].z = f64::NAN;
        let tube = |axis: Vec3, radius: f64, outward: f64| {
            shaped(Shape::Cylinder {
                origin: v(0.0, 0.0, 0.0),
                axis,
                radius,
                outward,
            })
        };
        let z = v(0.0, 0.0, 1.0);
        let flat_along = |normal: Vec3| shaped(Shape::Plane { normal });
        let bad = [
            ("no loop", ringed(Vec::new())),
            ("one corner", ringed(vec![vec![v(10.0, 0.0, 0.0)]])),
            ("a corner", endless),
            ("no normal", flat_along(v(0.0, 0.0, 0.0))),
            ("a level face", flat_along(z)),
            ("no axis", tube(v(0.0, 0.0, 0.0), 4.0, 1.0)),
            ("an axis across", tube(v(1.0, 0.0, 0.0), 4.0, 1.0)),
            ("no radius", tube(z, 0.0, 1.0)),
            ("an outward side", tube(z, 4.0, 0.5)),
            ("a box", shaped(Shape::Box)),
            (
                "an error",
                Patch {
                    error: f64::NAN,
                    ..good.clone()
                },
            ),
            (
                "an error below zero",
                Patch {
                    error: -1.0,
                    ..good.clone()
                },
            ),
            // Once round the axis: one edge of its own at every place.
            ("one end only", round(5.0, 1.0, vec![circle(5.0, 0.0, SAG)])),
        ];
        for (what, wall) in bad {
            let got = measure(&wall, &patches);
            assert!(got.open, "{what}");
        }

        let tol = tolerances();
        let blind = View {
            x: v(f64::NAN, 0.0, 0.0),
            ..upright()
        };
        let stopped = || false;
        let mut poll = Poll::new(&stopped, None);
        assert!(
            stuck(&good, &blind, &[], &[], &tol, &mut poll)
                .unwrap()
                .open
        );
        let nan = f64::NAN;
        for tol in [
            Tolerances { angle: nan, ..tol },
            Tolerances { height: nan, ..tol },
            Tolerances {
                overlap: nan,
                ..tol
            },
        ] {
            assert!(with(&good, &patches, &upright(), &tol).open);
        }
    }

    #[test]
    fn a_stop_or_a_spent_limit_ends_the_wall() {
        let wall = upright_wall(0.0, 30.0, 10.0, 20.0);
        let patches = [shelf(1, 20.0, 0.0, 30.0, false)];
        let ended = |stop: bool, limit: Option<u64>| {
            let stopped = move || stop;
            let mut poll = Poll::new(&stopped, limit);
            poll_stuck(&wall, &patches, &upright(), &tolerances(), &mut poll).err()
        };
        assert_eq!(ended(true, None), Some(Halt::Stopped));
        assert_eq!(ended(false, Some(1)), Some(Halt::Spent));
        assert_eq!(ended(false, None), None);
    }

    #[test]
    fn the_corner_a_loop_starts_at_changes_nothing() {
        let patches = [
            shelf(1, 10.0, 0.0, 10.0, false),
            shelf(2, 0.0, 0.0, 10.0, true),
        ];
        // One corner 0.004 off the plane, to either side, at each place in the loop.
        for off in [0.004, -0.004] {
            for start in 0..4 {
                let mut wall = upright_wall(0.0, 10.0, 0.0, 10.0);
                wall.rings[0][0].x += off;
                wall.rings[0].rotate_left(start);
                let got = measure(&wall, &patches);
                near(got.blocked, 100.0, 1e-6);
            }
        }
    }

    #[test]
    fn a_leaning_wall_is_looked_up_beyond_its_outermost_corner() {
        // Out by 0.9e-6 for each unit of height: 0.00306 at the top, where the roof ends.
        let (lean, high) = (0.9e-6, 3400.0);
        let top = 10.0 + lean * high;
        let wall = read(flat(
            v(1.0, 0.0, -lean),
            &[
                v(10.0, 0.0, 0.0),
                v(10.0, 10.0, 0.0),
                v(top, 10.0, high),
                v(top, 0.0, high),
            ],
        ));
        let roof = read(rect(high, top, 40.0, 0.0, 10.0, false));
        let got = measure(&wall, &[roof, shelf(2, 0.0, 0.0, 10.0, true)]);
        // 10 × 3400.
        near(got.blocked, 34_000.0, 1e-3);
    }

    #[test]
    fn a_far_origin_on_a_leaning_axis_changes_nothing() {
        let lean: f64 = 0.9e-6;
        let (sin, cos) = det::sin_cos(lean);
        let axis = v(sin, 0.0, cos);
        // The same axis, named by a point 10,000 along it: 0.009 to the side.
        let wall = cylinder(
            axis * 10_000.0,
            axis,
            12.0,
            -1.0,
            vec![circle(12.0, 0.0, SAG), circle(12.0, 30.0, SAG)],
        );
        let patches = [
            disc(1, 12.0, 0.0, true, SAG),
            disc(2, 12.0, 30.0, false, SAG),
        ];
        let got = measure(&wall, &patches);
        // 2π × 12 × 30.
        near(got.blocked, 2261.947, 1e-2);
    }

    #[test]
    fn a_blocker_is_looked_up_by_its_own_line_error() {
        // Its edge stands 0.05 short of the wall, within its own error of 0.1: looked up
        // 0.3 out. The wall's error would look 0.003 out and miss it.
        let roof = Patch {
            error: 0.1,
            ..rect(10.0, 10.05, 40.0, 0.0, 10.0, false)
        };
        let wall = upright_wall(0.0, 10.0, 0.0, 10.0);
        let got = measure(&wall, &[roof, shelf(2, 0.0, 0.0, 10.0, true)]);
        near(got.blocked, 100.0, 1e-6);
    }

    #[test]
    fn a_box_is_looked_up_by_the_walls_line_error() {
        // It reaches from the wall to x = 11. By its own error of 5 it would be looked up 15
        // out, past its end.
        let beside = Patch {
            error: 5.0,
            ..boxed(read(rect(10.0, 10.0, 11.0, 0.0, 10.0, false)))
        };
        let wall = upright_wall(0.0, 10.0, 0.0, 10.0);
        let got = measure(&wall, &[beside, shelf(2, 0.0, 0.0, 10.0, true)]);
        near(got.unsure, 100.0, 1e-6);
    }

    #[test]
    fn a_small_hole_is_looked_up_no_closer_to_its_axis_than_half_its_radius() {
        // Radius 0.004, and 3 × 1e-3 off it would be at 0.001: it is looked up at 0.002. The
        // roof is a ring from 0.0015 out.
        let fine = 1e-7;
        let wall = Patch {
            error: SAG,
            ..round(
                0.004,
                -1.0,
                vec![circle(0.004, 0.0, fine), circle(0.004, 10.0, fine)],
            )
        };
        let mut roof = read(disc(1, 0.004, 10.0, false, fine));
        roof.rings.push(circle(0.0015, 10.0, fine));
        let got = measure(&wall, &[roof, disc(2, 0.01, 0.0, true, fine)]);
        // 2π × 0.004 × 10.
        near(got.blocked, 0.251_327, 1e-6);
    }

    #[test]
    fn a_round_blocker_is_read_along_the_wall_not_once() {
        // An arched ceiling, its axis square to the wall: z = 2 + √(25 − (y − 5)²).
        let (y, z) = (v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0));
        let mut ring = arc(v(10.0, 5.0, 2.0), 5.0, y, z, 0.0, PI);
        ring.extend(arc(v(40.0, 5.0, 2.0), 5.0, y, z, PI, 0.0));
        let arch = cylinder(v(10.0, 5.0, 2.0), v(1.0, 0.0, 0.0), 5.0, -1.0, vec![ring]);
        let wall = upright_wall(0.0, 10.0, 0.0, 10.0);
        let got = measure(&wall, &[arch, shelf(2, 0.0, 0.0, 10.0, true)]);
        // 2 × 10 and half a disc of radius 5: 20 + 12.5 π. Read once, at y = 5, it is 70.
        near(got.blocked, 59.270, 0.5);
    }

    #[test]
    fn a_corner_on_the_circle_is_crossed() {
        let course = Course::Round {
            foot: v(0.0, 0.0, 0.0),
            centre: [0.0, 0.0],
            radius: 10.0,
            outward: 1.0,
            view: square_on(),
        };
        // A corner on the circle of radius 10, at 123.7°, between one inside and one outside.
        // Rounding puts the crossing just past the end of both its edges.
        let corner = [-5.551_809_508_801_359, 8.317_295_905_399_952];
        let ends = [
            [-7.081_382_318_667_213, 7.568_855_176_785_322_5],
            [-4.022_236_698_935_504_5, 9.065_736_634_014_58],
        ];
        let mut found = Vec::new();
        for end in ends {
            course.crossings([end, corner], 0.0, &mut found);
        }
        assert!(!found.is_empty());
        for at in found {
            near(at, 2.159_376_836_886_348, 1e-9);
        }
        // An edge with both ends outside crosses twice: at y = 5, at 30° and at 150°.
        let mut found = Vec::new();
        course.crossings([[-20.0, 5.0], [20.0, 5.0]], 0.0, &mut found);
        found.sort_by(f64::total_cmp);
        assert_eq!(found.len(), 2);
        near(found[0], PI / 6.0, 1e-12);
        near(found[1], 5.0 * PI / 6.0, 1e-12);
    }

    #[test]
    fn a_wall_without_any_area_is_told() {
        let wall = wall(&[(5.0, 5.0), (5.0, 5.0), (5.0, 5.0)]);
        let got = measure(&wall, &[]);
        near(got.total, 0.0, 0.0);
        assert!(got.open);
    }

    #[test]
    fn a_blocker_passed_over_by_its_bounds_is_counted() {
        let wall = upright_wall(0.0, 10.0, 0.0, 10.0);
        let patches = [shelf(1, 10.0, 0.0, 1.0, false)];
        let stopped = || false;
        let mut poll = Poll::new(&stopped, None);
        poll_stuck(&wall, &patches, &upright(), &tolerances(), &mut poll).unwrap();
        // The lid's 4 edges are looked at. The far one, at x = 40, is wholly on the other side
        // of the wall's line from where edges are counted: 3 are kept, and tried for crossings.
        // Two stretches, at y 0 to 1 and 1 to 10, each with the wall's 4 edges. The first: the
        // lid's 3, then 2 own edges and 1 blocker read. The second: 1 for the lid passed over,
        // then 2 own edges.
        assert_eq!(poll.used(), 4 + 3 + (4 + 3 + 3) + (4 + 1 + 2));
    }

    #[test]
    fn an_edge_is_dropped_only_clear_of_the_line() {
        for bend in [0.0, 0.5] {
            let band = Band {
                min: [2.0, 5.0],
                max: [6.0, 9.0],
                bend,
            };
            let kept = |a: [f64; 2], b: [f64; 2]| band.may_need(&[a, b]) && band.may_need(&[b, a]);
            // Ending on an end of the range, or a rounding short of it.
            for off in [0.0, 1e-12] {
                assert!(kept([1.0, 7.0], [2.0 - off, 7.0]));
                assert!(kept([6.0 + off, 7.0], [8.0, 7.0]));
                assert!(kept([3.0, 1.0], [4.0, 5.0 - off]));
            }
            // Anywhere beyond the line in y, and right across it.
            assert!(kept([3.0, 900.0], [4.0, 901.0]) && kept([-50.0, 0.0], [50.0, 10.0]));
            assert!(!kept([1.0, 7.0], [1.9, 7.0]) && !kept([6.1, 7.0], [8.0, 7.0]));
            assert!(!kept([3.0, 1.0], [4.0, 4.9]));
            // What can't be told is kept.
            assert!(kept([0.0, 0.0], [1.0, f64::NAN]) && kept([0.0, 0.0], [1.0, -f64::MAX]));
        }
    }

    /// Measures the wall looking at the edges it needs and at every edge, and checks that not
    /// a bit differs. Gives what is stuck, and the steps of both.
    fn same_as_with_every_edge(
        wall: &Patch,
        patches: &[Patch],
        view: &View,
        tol: &Tolerances,
    ) -> (Covered, [u64; 2]) {
        let (above, below) = around(wall, patches, view);
        let above: Vec<&Seen> = above.iter().collect();
        let below: Vec<&Seen> = below.iter().collect();
        let stopped = || false;
        let ways: [fn(&Band, &Edge) -> bool; 2] = [Band::may_need, |_, _| true];
        let [(got, few), (all, many)] = ways.map(|keep| {
            let mut poll = Poll::new(&stopped, None);
            let found = stuck_by(wall, view, [&above, &below], tol, &mut poll, keep).unwrap();
            (found, poll.used())
        });
        let bits = |c: &Covered| {
            let widest = c.widest.map(|(area, p)| [area, p.x, p.y, p.z]);
            (
                [c.total, c.blocked, c.unsure].map(f64::to_bits),
                widest.map(|w| w.map(f64::to_bits)),
                c.by.clone(),
                [c.open, c.sloped],
            )
        };
        assert_eq!(bits(&got), bits(&all), "{wall:?} under {patches:?}");
        (got, [few, many])
    }

    /// The patch with every point `p` at `by + p`.
    fn moved(patch: &Patch, by: Vec3) -> Patch {
        let mut patch = patch.clone();
        for p in patch.rings.iter_mut().flatten() {
            *p += by;
        }
        if let Shape::Cylinder { origin, .. } = &mut patch.shape {
            *origin += by;
        }
        patch
    }

    #[test]
    fn a_wall_among_many_posts_needs_few_edges() {
        // 8 x 8 posts of radius 2, 14 apart, in rows and columns: a plate with a hole for each,
        // z 5, and a cap of radius 5 over each, z 15.
        let places: Vec<Vec3> = (0..64)
            .map(|i| v(f64::from(i % 8) * 14.0, f64::from(i / 8) * 14.0, 0.0))
            .collect();
        let mut plate = read(rect(5.0, -20.0, 120.0, -20.0, 120.0, true));
        let mut patches = Vec::new();
        for (i, &at) in places.iter().enumerate() {
            let shift = |ring: Vec<Vec3>| ring.into_iter().map(|p| p + at).collect::<Vec<_>>();
            plate.rings.push(shift(circle(2.0, 5.0, SAG)));
            let mut cap = moved(&disc(i + 1, 5.0, 15.0, false, SAG), at);
            cap.rings.push(shift(circle(2.0, 15.0, SAG)));
            patches.push(cap);
        }
        patches.push(plate);
        let post = round(
            2.0,
            1.0,
            vec![circle(2.0, 5.0, SAG), circle(2.0, 15.0, SAG)],
        );
        let mut sum = [0; 2];
        for view in [upright(), square_on()] {
            for &at in &places {
                let (got, steps) =
                    same_as_with_every_edge(&moved(&post, at), &patches, &view, &tolerances());
                // 2π x 2 x 10.
                near(got.blocked, 125.664, 0.05);
                sum = [sum[0] + steps[0], sum[1] + steps[1]];
            }
        }
        assert!(sum[0] * 5 < sum[1], "{sum:?}");
    }

    /// Corners on a coarse grid, so that they often lie on a wall's line, its ends or its
    /// circle, and with no line error exactly there.
    #[test]
    fn random_walls_measure_as_with_every_edge() {
        let mut rng = Rng::new(39288);
        let turned = View::along(v(0.0, 0.0, 1.0)).unwrap();
        let (sin, cos) = det::sin_cos(0.6);
        let turned = View {
            up: turned.up,
            x: turned.x * cos + turned.y * sin,
            y: turned.y * cos - turned.x * sin,
        };
        let views = [upright(), square_on(), turned];
        let (mut stuck, mut fewer, mut unsure) = (0, 0, 0);
        for _ in 0..10_000 {
            let far = rng.pick(&[0.0, 0.0, 0.3, 1e5]).unwrap();
            let by = v(far, -2.0 * far, 0.5 * far);
            let error = rng.pick(&[0.0, SAG, 0.25]).unwrap();
            let wall = if rng.chance(0.5) {
                let (y0, z0) = (rng.grid(0.0, 4.0, 1.0), rng.grid(0.0, 4.0, 1.0));
                let (y1, z1) = (y0 + rng.grid(1.0, 5.0, 1.0), z0 + rng.grid(1.0, 5.0, 1.0));
                if rng.chance(0.3) {
                    wall(&[(y0, z0), (y1, z0), (y1, z1)])
                } else {
                    upright_wall(y0, y1, z0, z1)
                }
            } else {
                let radius = rng.grid(1.0, 4.0, 1.0);
                let outward = rng.pick(&[1.0, -1.0]).unwrap();
                let rings = vec![circle(radius, 1.0, 0.05), circle(radius, 6.0, 0.05)];
                moved(&round(radius, outward, rings), v(10.0, 3.0, 0.0))
            };
            let patches: Vec<Patch> = (0..=rng.below(5))
                .map(|i| {
                    let z = rng.grid(-2.0, 10.0, 1.0);
                    let up = rng.chance(0.5);
                    let (x, y) = (rng.grid(4.0, 14.0, 1.0), rng.grid(-4.0, 8.0, 1.0));
                    let mut patch = match rng.below(3) {
                        0 => {
                            let (w, h) = (rng.grid(1.0, 8.0, 1.0), rng.grid(1.0, 8.0, 1.0));
                            rect(z, x, x + w, y, y + h, up)
                        }
                        1 => {
                            let mut disc = disc(0, rng.grid(2.0, 6.0, 1.0), z, up, 0.05);
                            disc.rings.push(circle(1.0, z, 0.05));
                            moved(&disc, v(x, y, 0.0))
                        }
                        // On a slope of 45° along x.
                        _ => {
                            let mut corner = || {
                                let x = rng.grid(4.0, 16.0, 1.0);
                                v(x, rng.grid(-4.0, 10.0, 1.0), z + x - 10.0)
                            };
                            let corners = [corner(), corner(), corner(), corner()];
                            let side = if up { 1.0 } else { -1.0 };
                            flat(v(-side, 0.0, side), &corners)
                        }
                    };
                    patch.face = i + 1;
                    patch.solid = usize::from(rng.chance(0.3));
                    patch.error = error;
                    if rng.chance(0.15) {
                        patch = boxed(patch);
                    }
                    moved(&patch, by)
                })
                .collect();
            let wall = moved(&Patch { error, ..wall }, by);
            let view = rng.pick(&views).unwrap();
            let (got, [few, many]) = same_as_with_every_edge(&wall, &patches, &view, &tolerances());
            stuck += usize::from(got.blocked > 0.0);
            unsure += usize::from(got.unsure > 0.0);
            fewer += usize::from(few < many);
        }
        // The scenes are worth comparing.
        assert!(
            stuck > 1000 && unsure > 200 && fewer > 1000,
            "{stuck} {unsure} {fewer}"
        );
    }
}
