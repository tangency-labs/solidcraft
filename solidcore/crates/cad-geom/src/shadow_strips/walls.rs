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
use super::strips::{Covered, SAME_LIMIT, count};
use super::{Halt, Patch, Poll, Shape, Tolerances, View, around};
use crate::det;
use crate::vec_geom::{EPS, Vec3Geom as _};

/// How many outline errors off the wall a blocker is looked up: its own, or the wall's where that
/// is the larger. Closer, a blocker that ends at the wall could be missed, or the place could lie
/// inside a round wall that is made of flat pieces.
pub(super) const OFF: f64 = 3.0;

/// A box is looked up here as well, in the wall's own outline errors. Its bounds are exact, and
/// one that reaches less far than [`OFF`] off a wall with a corner further out would be missed.
const BOX_OFF: f64 = 2.0;

/// Whether a face of this shape is looked at as a wall along `up`, within `angle` radians: a plane
/// whose normal is square to it, or a cylinder whose axis runs along it. A piece is where the
/// curved face itself runs along `up`, and also where its own plane does, or leans back from the
/// [side](side_of) its face is on: then it is looked at from that side only.
pub(super) fn is_wall(shape: &Shape, up: Vec3, angle: f64) -> bool {
    let Some(up) = up.normalized() else {
        return false;
    };
    match shape {
        Shape::Plane { normal, .. } => normal
            .normalized()
            .is_some_and(|n| n.dot(up).abs() <= angle),
        Shape::Cylinder { axis, .. } => axis
            .normalized()
            .is_some_and(|a| a.cross(up).len() <= angle),
        Shape::Piece { normal, .. } => match (side_of(shape, up, angle), normal.normalized()) {
            (Some(side), Some(n)) => side == 0.0 || n.dot(up) * side <= angle,
            _ => false,
        },
        Shape::Box => false,
    }
}

/// The side of a wall that it is judged from: 1.0 or -1.0 for a piece whose curved face looks up
/// or down along `up`, a direction of length one, by more than `angle` radians, and 0.0 for any
/// other wall, which is judged both ways. A curved face that turns over has pieces that run along
/// `up` or lean back from the side their face is on, but what lies on that side covers them all the
/// same. `None` for a piece whose face has no direction.
pub(super) fn side_of(shape: &Shape, up: Vec3, angle: f64) -> Option<f64> {
    let Shape::Piece { faces, .. } = shape else {
        return Some(0.0);
    };
    let share = faces.normalized()?.dot(up);
    Some(if share.abs() <= angle {
        0.0
    } else {
        share.signum()
    })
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
    let piece = matches!(wall.shape, Shape::Piece { .. });
    let Some(wall) = Wall::of(wall, view, tol) else {
        out.open = true;
        return Ok(out);
    };
    // A piece of a curved wall may be narrower than what counts: stuck from end to end it does,
    // or many of them side by side would never be.
    let overlap = if piece {
        let long = (wall.to - wall.from) * wall.course.scale();
        tol.overlap.min(long - 2.0 * SAME_LIMIT)
    } else {
        tol.overlap
    };
    out.lean = wall.lean;
    let mut near = wall.near(view.up, above, below, tol, piece);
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

        let mut own: Vec<Heights> = own
            .iter()
            .map(|&e| [height_at(e, left), height_at(e, right)])
            .collect();
        own.sort_by(|a, b| (a[0] + a[1]).total_cmp(&(b[0] + b[1])));
        let (spans, alone) = own.as_chunks::<2>();
        out.open |= !alone.is_empty();
        let long = (right - left) * wall.course.scale();
        for &[low, high] in spans {
            out.total += long * 0.5 * ((high[0] - low[0]) + (high[1] - low[1]));
        }
        // With nothing over it, or nothing under it, it is free.
        if !(over.iter().any(|b| b.up) && over.iter().any(|b| !b.up)) {
            continue;
        }

        // Between two limits every height that is a straight line can be measured exactly. For
        // any other, the stretch is read at the ends and the middle of each step, and is a
        // straight line between two of those: where one of them is stuck, so is some wall.
        let stepped = over.iter().any(|b| b.rise == Rise::Curved);
        out.sloped |= over.iter().any(|b| b.rise != Rise::Straight);
        let halves = if stepped {
            tol.steps.max(1).saturating_mul(2)
        } else {
            1
        };
        let heights = |at: f64| -> Vec<f64> {
            let over = over.iter();
            over.map(|b| b.height(view, wall.course.beside(at, b.off)))
                .collect()
        };
        let place = |half: usize| {
            if half == halves {
                right
            } else {
                left + (right - left) * (half as f64 / halves as f64)
            }
        };
        let mut before = heights(left);
        for half in 0..halves {
            poll.tick(count(own.len() + over.len()))?;
            let (from, to) = (place(half), place(half + 1));
            let after = heights(to);
            let found: Vec<Found> = over
                .iter()
                .zip(before.iter().zip(&after))
                .map(|(b, (&from, &to))| b.found([from, to]))
                .collect();
            let read: Vec<Found> = found.iter().copied().filter(|f| f.face.is_some()).collect();
            let [t0, t1] = [half, half + 1].map(|h| h as f64 / halves as f64);
            let spans: Vec<[Heights; 2]> = spans
                .iter()
                .map(|span| span.map(|e| [mix(e, t0), mix(e, t1)]))
                .collect();
            let part = Part {
                run: [from, to],
                scale: wall.course.scale(),
                spans: &spans,
                height: tol.height_if(piece || over.iter().any(|b| b.seen.piece)),
                sure: stepped && long > tol.overlap,
            };
            known.add(&part, &read, poll)?;
            any.add(&part, &found, poll)?;
            before = after;
        }
    }

    out.open |= out.total.is_nan() || out.total <= 0.0;
    for run in known.counted(&wall.course, overlap) {
        out.blocked += run.area;
        out.by.extend(run.by);
        if let Some((area, at, height)) = run.widest
            && out.widest.is_none_or(|(widest, _)| area > widest)
        {
            out.widest = Some((area, wall.course.on_surface(at, height)));
        }
    }
    let any: f64 = any
        .counted(&wall.course, overlap)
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
        /// Of a piece, which may lean far more than a flat wall: the plane that its corners lie in.
        own: Option<Plane>,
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

/// The plane that a piece's corners lie in.
#[derive(Clone, Copy)]
struct Plane {
    /// Square to it, of any length.
    normal: Vec3,
    on: Vec3,
    /// How far along the wall's `out` the innermost corner lies.
    inner: f64,
}

impl Plane {
    /// `None` for a ring that holds no area. `out` is the wall's.
    fn of(ring: &[Vec3], out: Vec3) -> Option<Plane> {
        let &on = ring.first()?;
        let normal = around(ring).fold(Vec3::default(), |sum, (p, q)| {
            sum + (*p - on).cross(*q - on)
        });
        let inner = ring
            .iter()
            .map(|p| p.dot(out))
            .fold(f64::INFINITY, f64::min);
        (normal.len2() > 0.0).then_some(Plane { normal, on, inner })
    }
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
                own,
                up,
                ..
            } => {
                let level = along * at + up * height;
                let far = own.map_or(offset, |Plane { normal, on, inner }| {
                    let far = normal.dot(on - level) / normal.dot(out);
                    // No further than its corners, which also settles a plane square to `out`.
                    far.max(inner).min(offset)
                });
                level + out * far
            }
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
    /// How far its surface moves out of the line or circle it is walked along, over its height.
    lean: f64,
}

impl Wall {
    /// `None` when the wall, the view or a tolerance can't be used.
    fn of(patch: &Patch, view: &View, tol: &Tolerances) -> Option<Wall> {
        let finite = view.is_finite() && patch.is_finite() && tol.is_finite();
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

        let (course, edges, from, to, lean) = match patch.shape {
            Shape::Plane { normal, .. } | Shape::Piece { normal, .. } => {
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
                    own: match (&patch.shape, patch.rings.as_slice()) {
                        (Shape::Piece { .. }, [ring]) => Plane::of(ring, out),
                        _ => None,
                    },
                    up,
                    seen: [see(along), see(out)],
                };
                let normal = normal.normalized()?;
                let mut lean = normal.dot(up).abs() * (high - low);
                // A flat wall leans by next to nothing, a piece by any angle: it goes by the slope.
                if matches!(patch.shape, Shape::Piece { .. }) {
                    let level = normal.cross(up).len();
                    if !(level.is_finite() && level > 0.0) {
                        return None;
                    }
                    lean /= level;
                }
                (course, edges, from, to, lean)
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
                // It is walked round its middle.
                let lean = axis.cross(up).len() * 0.5 * (high - low);
                (course, edges, -PI, PI, lean)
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
            // Less is the rounding of a direction.
            lean: if lean > SAME_LIMIT { lean } else { 0.0 },
        })
    }

    /// The blockers that reach high or low enough and come close enough to matter.
    fn near<'a>(
        &self,
        up: Vec3,
        above: &[&'a Seen],
        below: &[&'a Seen],
        tol: &Tolerances,
        piece: bool,
    ) -> Vec<Near<'a>> {
        let blockers = above
            .iter()
            .map(|&seen| (seen, true))
            .chain(below.iter().map(|&seen| (seen, false)));
        blockers
            .flat_map(|(seen, above)| {
                let error = self.error.max(0.0);
                if matches!(seen.shape, Shape::Box) {
                    [Some(OFF * error), Some(BOX_OFF * error)].map(|off| (seen, above, off))
                } else {
                    [Some(OFF * seen.error.max(error)), None].map(|off| (seen, above, off))
                }
            })
            .filter_map(|(seen, above, off)| {
                let off = off?;
                let height = tol.height_if(piece || seen.piece);
                let reaches = if above {
                    seen.high > self.low + height
                } else {
                    seen.low < self.high - height
                };
                let (min, max) = self.reach(off);
                let close = seen.min[0] <= max[0]
                    && min[0] <= seen.max[0]
                    && seen.min[1] <= max[1]
                    && min[1] <= seen.max[1];
                let rise = match seen.shape {
                    Shape::Plane { normal, .. } => self.rise(normal, up, off),
                    Shape::Cylinder { .. } => Rise::Curved,
                    Shape::Piece { .. } | Shape::Box => Rise::Straight,
                };
                (reaches && close).then_some(Near {
                    seen,
                    up: above,
                    off,
                    rise,
                    edges: Vec::new(),
                })
            })
            .collect()
    }

    /// How the height of a plane, looked up `off` the wall, runs along it.
    fn rise(&self, normal: Vec3, up: Vec3, off: f64) -> Rise {
        match self.course {
            Course::Straight { out, .. } => {
                // From the wall to the place it is looked up the plane rises by this much.
                let away = normal.dot(out).abs() * off;
                if away <= SAME_LIMIT * normal.dot(up).abs() {
                    Rise::Straight
                } else {
                    Rise::Beside
                }
            }
            Course::Round { .. } if normal.cross(up).len() <= SAME_LIMIT => Rise::Straight,
            Course::Round { .. } => Rise::Curved,
        }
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
    /// How its height runs along the wall.
    rise: Rise,
    /// The edges of its outline that this wall has to look at.
    edges: Vec<Edge>,
}

/// How the height of a blocker runs along a wall.
#[derive(Clone, Copy, PartialEq)]
enum Rise {
    /// In a straight line, the same at the wall as where it is looked up.
    Straight,
    /// In a straight line, but at the wall itself it is another one.
    Beside,
    /// In no straight line.
    Curved,
}

/// The heights of a line at the two ends of a part of a wall.
type Heights = [f64; 2];

/// The height at `t` of the way from one end to the other.
fn mix([from, to]: Heights, t: f64) -> f64 {
    from + (to - from) * t
}

/// Where between the two ends one line passes the other.
fn meet(a: Heights, b: Heights) -> Option<f64> {
    let (from, to) = (a[0] - b[0], a[1] - b[1]);
    ((from > 0.0) != (to > 0.0)).then(|| from / (from - to))
}

impl Near<'_> {
    /// How high it stands over a point of the picture that it holds. A box is in the way from
    /// its bottom to its top.
    fn height(&self, view: &View, at: [f64; 2]) -> f64 {
        match (self.seen.shape, self.up) {
            (Shape::Box, true) => self.seen.high,
            (Shape::Box, false) => self.seen.low,
            _ => self.seen.height(view, at),
        }
    }

    fn found(&self, height: Heights) -> Found {
        let boxed = matches!(self.seen.shape, Shape::Box);
        Found {
            up: self.up,
            height,
            face: (!boxed).then_some(self.seen.face),
        }
    }
}

/// A blocker over or under a part of a wall.
#[derive(Clone, Copy)]
struct Found {
    up: bool,
    height: Heights,
    /// `None` for a box.
    face: Option<usize>,
}

/// A part of a wall along which every height is taken as a straight line.
struct Part<'a> {
    /// The positions it lies between.
    run: [f64; 2],
    /// The length of wall to one unit of position.
    scale: f64,
    /// What the wall itself holds there: each time its lower and its upper edge.
    spans: &'a [[Heights; 2]],
    /// How much must be stuck to count.
    height: f64,
    /// Any stuck piece of it counts, however short: it is a step of a longer stretch, and its
    /// true length is not known.
    sure: bool,
}

/// The highest of some lines all along a part: where each takes over, from 0 on, and the line.
/// It goes through the lines once for each that it gives.
fn highest(lines: &[Heights], poll: &mut Poll<'_>) -> Result<Vec<(f64, Heights)>, Halt> {
    let steepness = |line: Heights| line[1] - line[0];
    let mut found: Vec<(f64, Heights)> = Vec::new();
    poll.tick(count(lines.len()))?;
    let first = lines.iter().copied().reduce(|best, line| {
        let ahead = line[0] > best[0] || (line[0] == best[0] && line[1] > best[1]);
        if ahead { line } else { best }
    });
    let mut next = first.map(|line| (0.0, line));
    while let Some((from, line)) = next.take() {
        found.push((from, line));
        poll.tick(count(lines.len()))?;
        // Only a steeper line can pass it further on. Each one is steeper than the last, so
        // this ends.
        for &other in lines {
            let gain = steepness(other) - steepness(line);
            if gain > 0.0 && other[1] > line[1] {
                let at = ((line[0] - other[0]) / gain).max(from);
                let sooner = next.is_none_or(|(best, passing): (f64, Heights)| {
                    at < best || (at == best && steepness(other) > steepness(passing))
                });
                if at < 1.0 && sooner {
                    next = Some((at, other));
                }
            }
        }
    }
    Ok(found)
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
    /// It counts however short it is.
    sure: bool,
}

/// The stuck wall found so far, in runs from one end to the other.
#[derive(Default)]
struct Tally(Vec<Run>);

impl Tally {
    /// Adds what is stuck of one part: of each span of wall there, what lies under the highest
    /// blocker above and over the lowest below.
    fn add(&mut self, part: &Part<'_>, found: &[Found], poll: &mut Poll<'_>) -> Result<(), Halt> {
        let lines = |up: bool| found.iter().filter(move |f| f.up == up).map(|f| f.height);
        let above: Vec<Heights> = lines(true).collect();
        let below: Vec<Heights> = lines(false).map(|h| h.map(|z| -z)).collect();
        if above.is_empty() || below.is_empty() {
            return Ok(());
        }
        // From where one blocker takes over from another to the next such place, both ways.
        let above = highest(&above, poll)?;
        let below = highest(&below, poll)?;
        let until = |lines: &[(f64, Heights)], i: usize| lines.get(i + 1).map_or(1.0, |l| l.0);
        let (mut i, mut j, mut from) = (0, 0, 0.0);
        while let (Some(&(_, roof)), Some(&(_, floor))) = (above.get(i), below.get(j)) {
            let (roof_to, floor_to) = (until(&above, i), until(&below, j));
            let to = roof_to.min(floor_to);
            self.between([from, to], roof, floor.map(|z| -z), part, found, poll)?;
            i += usize::from(roof_to <= to);
            j += usize::from(floor_to <= to);
            from = to;
        }
        Ok(())
    }

    /// Adds what is stuck between two places of a part, under one line and over another. Cut
    /// where any two lines pass each other, each piece has four straight sides.
    fn between(
        &mut self,
        [from, to]: [f64; 2],
        roof: Heights,
        floor: Heights,
        part: &Part<'_>,
        found: &[Found],
        poll: &mut Poll<'_>,
    ) -> Result<(), Halt> {
        let own = part.spans.as_flattened();
        poll.tick(count(own.len()))?;
        let mut cuts: Vec<f64> = own
            .iter()
            .flat_map(|&edge| [meet(roof, edge), meet(floor, edge)])
            .chain([meet(roof, floor)])
            .flatten()
            .filter(|t| from < *t && *t < to)
            .chain([from, to])
            .collect();
        cuts.sort_by(f64::total_cmp);
        let place = |t: f64| mix(part.run, t);
        for ends in cuts.windows(2) {
            let &[start, end] = ends else { continue };
            poll.tick(count(part.spans.len()))?;
            let middle = 0.5 * (start + end);
            for &[low, high] in part.spans {
                let higher = |a: Heights, b: Heights| mix(a, middle) > mix(b, middle);
                let low = if higher(floor, low) { floor } else { low };
                let high = if higher(high, roof) { roof } else { high };
                let tall = mix(high, middle) - mix(low, middle);
                if tall <= part.height || end <= start {
                    continue;
                }
                poll.tick(count(found.len()))?;
                let (at, until) = (place(start), place(end));
                let area = part.scale * (until - at) * tall;
                if self.0.last().is_none_or(|run| at - run.to > SAME_LIMIT) {
                    self.0.push(Run {
                        from: at,
                        to: until,
                        area: 0.0,
                        by: BTreeSet::new(),
                        widest: None,
                        sure: false,
                    });
                }
                let Some(run) = self.0.last_mut() else {
                    continue;
                };
                run.to = until;
                run.area += area;
                run.sure |= part.sure;
                // In the way of some of it, at least at one end.
                let blocks = |f: &&Found| {
                    [start, end].iter().any(|&t| {
                        let past = if f.up {
                            mix(f.height, t) - mix(low, t)
                        } else {
                            mix(high, t) - mix(f.height, t)
                        };
                        past > part.height
                    })
                };
                run.by
                    .extend(found.iter().filter(blocks).filter_map(|f| f.face));
                if run.widest.is_none_or(|(widest, ..)| area > widest) {
                    let half_way = 0.5 * (mix(low, middle) + mix(high, middle));
                    run.widest = Some((area, place(middle), half_way));
                }
            }
        }
        Ok(())
    }

    /// The runs longer along the wall than `overlap`, and those that count anyway. Round a whole turn, the last one goes on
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
            first.sure |= last.sure;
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
            run.sure || course.scale() * (run.to - run.from + joined) > overlap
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
    use super::{Band, Course, is_wall, side_of, stuck, stuck_by};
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

    /// A wall whose one corner lies 0.002 out is looked up from there, and a box that reaches
    /// 0.0045 out of its surface must still be met.
    #[test]
    fn a_box_just_off_a_wall_with_a_loose_corner_is_met() {
        let corners = [(10.0, 0.0), (10.0, 30.0), (10.0, 30.0), (10.002, 0.0)];
        let heights = [0.0, 0.0, 10.0, 10.0];
        let corners: Vec<Vec3> = std::iter::zip(corners, heights)
            .map(|((x, y), z)| v(x, y, z))
            .collect();
        let wall = read(flat(v(1.0, 0.0, 0.0), &corners));
        let floor = shelf(2, 0.0, 0.0, 30.0, true);
        let under = |x: f64| {
            let lid = boxed(rect(5.0, 10.0, x, 0.0, 30.0, true));
            measure(&wall, &[lid, floor.clone()])
        };
        // 30 × 5, between the floor and the box.
        near(under(10.0045).unsure, 150.0, 1e-6);
        near(under(10.0045).blocked, 0.0, 0.0);
        // One that ends at the wall's outermost corner isn't in its way.
        near(under(10.002).unsure, 0.0, 0.0);
    }

    /// The outline of so thin a wall has stretches of 0.02 only. Each is still read in steps, or the
    /// little that is stuck would be missed or taken for more.
    #[test]
    fn a_thin_round_wall_under_a_round_roof_is_read_in_steps() {
        let ring = [circle(0.05, 0.0, SAG), circle(0.05, 10.0, SAG)];
        let wall = read(round(0.05, 1.0, ring.to_vec()));
        // The underside of a cylinder of radius 0.0531 along Y, its axis at z 5.06.
        let (x, up) = (v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let end = |y: f64, from: f64, to: f64| arc(v(0.0, y, 5.06), 0.0531, x, up, from, to);
        let mut under = end(-1.0, -PI, 0.0);
        under.extend(end(1.0, 0.0, -PI));
        let roof = read(Patch {
            face: 1,
            ..cylinder(
                v(0.0, 0.0, 5.06),
                v(0.0, 1.0, 0.0),
                0.0531,
                1.0,
                vec![under],
            )
        });
        let floor = read(Patch {
            face: 2,
            ..rect(5.055, -1.0, 1.0, -1.0, 1.0, true)
        });
        // Looked up at radius 0.053, where it is over 0: the integral over θ of
        // 0.05 × (0.005 − √(0.0531² − (0.053 cos θ)²)).
        near(measure(&wall, &[roof, floor]).blocked, 1.5914e-05, 1e-6);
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
        // The height 5 + y up to y = 5, then 10: 37.5 + 50. And 4 + y up to y = 6, then 10:
        // 42 + 40. The roof's edge over the wall is straight, so no steps are needed.
        for steps in [0, 1, 4, 16] {
            near(stepped(5.0, steps), 87.5, 1e-9);
            near(stepped(4.0, steps), 82.0, 1e-9);
        }
    }

    /// The wall x = 10 over y 0..`long` and z 0..10, a floor under it, and over it a blade
    /// z = `slope` (y - `zero`) for y in `from`..`to`.
    fn under_a_blade(long: f64, slope: f64, zero: f64, from: f64, to: f64) -> Covered {
        let at = |x: f64, y: f64| v(x, y, slope * (y - zero));
        let blade = read(flat(
            v(0.0, slope, -1.0),
            &[at(10.0, from), at(20.0, from), at(20.0, to), at(10.0, to)],
        ));
        let floor = shelf(2, 0.0, 0.0, long, true);
        measure(&upright_wall(0.0, long, 0.0, 10.0), &[blade, floor])
    }

    #[test]
    fn a_stuck_wedge_is_found_wherever_it_lies() {
        // The blade is above the floor from y = 5.02 on, and 5 high at its end: ½ × 0.02 × 5.
        let got = under_a_blade(10.0, 250.0, 5.02, 5.0, 5.04);
        near(got.blocked, 0.05, 1e-6);
        // Above the floor from y = 0.484375 + 1/700 on. At 0.5 it is 700 × 0.015625 - 1 =
        // 9.9375 high, 0.0141964 further: ½ × 0.0141964 × 9.9375.
        let got = under_a_blade(0.5, 700.0, 0.484_375 + 1.0 / 700.0, 0.0, 0.5);
        near(got.blocked, 0.070_538, 1e-6);
        assert!(!got.sloped, "it is measured without steps");
    }

    /// Round a post the same blade is no straight line, so it is read in steps: a step that is
    /// stuck at one end only still counts.
    #[test]
    fn a_step_stuck_at_one_end_is_not_lost() {
        // Its corners are 2 apart, so that none lies between y = 0 and 0.5.
        let rings = vec![circle(10.0, 0.0, 0.05), circle(10.0, 10.0, 0.05)];
        let post = round(10.0, 1.0, rings);
        let at = |x: f64, y: f64| v(x, y, 700.0 * (y - 0.484_375) - 1.0);
        let blade = read(flat(
            v(0.0, 700.0, -1.0),
            &[at(9.0, 0.0), at(20.0, 0.0), at(20.0, 0.5), at(9.0, 0.5)],
        ));
        let got = with(
            &post,
            &[blade, disc(2, 20.0, 0.0, true, SAG)],
            &square_on(),
            &tolerances(),
        );
        // As on the flat wall, but for 0.1% of slant and 0.03% of offset.
        near(got.blocked, 0.0705, 0.002);
        assert!(got.sloped);
    }

    /// Blades side by side, each crossing the next: the ways up and down change over from one
    /// to the other within the stretch.
    #[test]
    fn blades_that_cross_over_a_wall_are_each_taken_where_they_reach_furthest() {
        let blade = |face: usize, slope: f64, at_0: f64| {
            let at = |x: f64, y: f64| v(x, y, at_0 + slope * y);
            read(Patch {
                face,
                ..flat(
                    v(0.0, slope, -1.0),
                    &[at(10.0, 0.0), at(20.0, 0.0), at(20.0, 10.0), at(10.0, 10.0)],
                )
            })
        };
        // The higher of 8 - 2y, 2 and 2y - 12: 8 to 2 over 3, 2 over 4, then 2 to 8 over 3.
        // The last one down here, 1, is under them all.
        let patches = [
            blade(1, -2.0, 8.0),
            blade(2, 0.0, 2.0),
            blade(3, 2.0, -12.0),
            blade(4, 0.0, 1.0),
            shelf(5, 0.0, 0.0, 10.0, true),
        ];
        let got = measure(&upright_wall(0.0, 10.0, 0.0, 10.0), &patches);
        // 15 + 8 + 15.
        near(got.blocked, 38.0, 1e-9);
        assert_eq!(got.by, BTreeSet::from([1, 2, 3, 4, 5]));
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
                on: v(0.0, 0.0, 0.0),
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
                Shape::Plane { normal, on } => (*normal, *on) = (turn(*normal), turn(*on)),
                Shape::Cylinder { origin, axis, .. } => {
                    (*origin, *axis) = (turn(*origin), turn(*axis));
                }
                Shape::Piece { normal, faces } => (*normal, *faces) = (turn(*normal), turn(*faces)),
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
    fn narrow_wall_pieces_under_one_lid_are_stuck() {
        let patches = [
            shelf(1, 10.0, -1.0, 11.0, false),
            shelf(2, 0.0, -1.0, 11.0, true),
        ];
        let out = v(1.0, 0.0, 0.0);
        let shape = Shape::Piece {
            normal: out,
            faces: out,
        };
        let stuck: f64 = (0..1000)
            .map(|i| {
                let from = f64::from(i) * 0.0015;
                let strip = upright_wall(from, from + 0.0015, 0.0, 10.0);
                measure(&Patch { shape, ..strip }, &patches).blocked
            })
            .sum();
        // 1,000 × 0.0015 × 10.
        near(stuck, 15.0, 1e-6);
    }

    /// The angle asked for is the same as for a whole face.
    #[test]
    fn a_piece_is_a_wall_where_it_or_its_face_runs_along_the_view() {
        let up = v(0.0, 0.0, 1.0);
        let at = |lean: f64, faces: Vec3| {
            let normal = v(2.0, 0.0, 2.0 * lean);
            let shape = Shape::Piece { normal, faces };
            (is_wall(&shape, up, 1e-6), side_of(&shape, up, 1e-6))
        };
        // Its face looks up: it leans back below, runs along the view, or is no wall.
        for (lean, wanted) in [
            (-0.1, true),
            (-2e-6, true),
            (0.0, true),
            (0.9e-6, true),
            (2e-6, false),
            (0.5e-4, false),
        ] {
            assert_eq!(at(lean, up * 5.0), (wanted, Some(1.0)), "{lean}");
            assert_eq!(at(-lean, -up), (wanted, Some(-1.0)), "{lean}");
            // Its face is level, whatever its own plane does.
            for share in [0.0, 0.9e-6, -0.9e-6] {
                assert_eq!(at(lean, v(1.0, 0.0, share)), (true, Some(0.0)), "{lean}");
            }
            assert_eq!(at(lean, v(0.0, 0.0, 0.0)), (false, None), "{lean}");
        }
        assert_eq!(at(0.0, v(1.0, 0.0, 2e-6)).1, Some(1.0));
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
        let flat_along = |normal: Vec3| {
            let on = v(10.0, 0.0, 0.0);
            shaped(Shape::Plane { normal, on })
        };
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
        near(got.lean, 0.00306, 1e-9);
        // One that is upright but for rounding has none.
        let upright = upright_wall(0.0, 10.0, 0.0, 10.0);
        assert_eq!(measure(&upright, &[]).lean, 0.0);
    }

    /// A piece that leans back from the side its face is on, out by 0.5 over its height of 100.
    #[test]
    fn a_leaning_piece_tells_its_lean_and_a_point_of_its_own() {
        let corners = [
            v(0.0, 0.0, 0.0),
            v(0.0, 10.0, 0.0),
            v(0.5, 10.0, 100.0),
            v(0.5, 0.0, 100.0),
        ];
        let normal = v(1000.0, 0.0, -5.0).normalized().unwrap();
        let (up, level) = (v(0.0, 0.0, 1.0), v(1.0, 0.0, 0.0));
        let patches = [
            read(rect(100.0, 0.0, 40.0, 0.0, 10.0, false)),
            read(rect(0.0, 0.0, 40.0, 0.0, 10.0, true)),
        ];
        // The curved face may be level where the piece is not, and the piece then keeps a level normal.
        for (normal, faces) in [(normal, up), (level, level)] {
            let piece = Patch {
                shape: Shape::Piece { normal, faces },
                error: 0.05,
                ..flat(normal, &corners)
            };
            let got = measure(&piece, &patches);
            near(got.blocked, 1000.0, 1e-6);
            // Half way up, on the piece: 0.25 out.
            let (_, at) = got.widest.unwrap();
            assert!(at.dist(v(0.25, 5.0, 50.0)) < 1e-9, "{at:?}");
            // All of its lean. The corners are on the curved face, but between them it may still lie as far
            // in as its error, so none of the lean is taken off for that.
            if faces == up {
                near(got.lean, 0.5, 1e-9);
            }
        }
    }

    /// The lean goes by the slope: a plane with the normal (1, 0, -0.5) moves out by 0.5 for each 1 up, so
    /// by 50 over 100. By the sine of its angle it would be 0.5 / √1.25 × 100 = 44.72.
    #[test]
    fn a_steeply_leaning_piece_tells_how_far_it_moves_out() {
        let corners = [
            v(0.0, 0.0, 0.0),
            v(0.0, 10.0, 0.0),
            v(50.0, 10.0, 100.0),
            v(50.0, 0.0, 100.0),
        ];
        let normal = v(1.0, 0.0, -0.5).normalized().unwrap();
        let faces = v(0.0, 0.0, 1.0);
        let piece = Patch {
            shape: Shape::Piece { normal, faces },
            error: 0.05,
            ..flat(normal, &corners)
        };
        near(measure(&piece, &[]).lean, 50.0, 1e-9);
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
        // lid's 3. The second: 1 for the lid passed over. Nothing is under the wall, so no
        // height is read.
        assert_eq!(poll.used(), 4 + 3 + (4 + 3) + (4 + 1));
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
        match &mut patch.shape {
            Shape::Plane { on, .. } => *on += by,
            Shape::Cylinder { origin, .. } => *origin += by,
            Shape::Piece { .. } | Shape::Box => {}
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
