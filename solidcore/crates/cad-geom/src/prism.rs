//! The profile of a straight part, read back from its faces: the directions it can run along
//! ([`suggest_runs`]) and, along one of them, the outline of its ends as lines, arcs and circles
//! ([`profile`]). What its sketch is held by is in [`crate::prism_rules`].
//!
//! The outline is taken from the edges of an end face, never from a cut through the middle, and each
//! wall must run from end to end with the area of its whole side: a blind pocket leaves a floor and
//! a wall that is too short, and both are named in [`Profile::unresolved`].

use std::f64::consts::{PI, TAU};

use cad_values::{Plane, Vec2, Vec3};

use crate::det::DetMath;
use crate::turned::{
    Axis, Face, Shape, Support, Tolerance, Triangles, corner_points, reach, share, to_segment,
};
use crate::vec_geom::{Vec2Geom, Vec3Geom};

/// An edge of a face, as its loop runs along it.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// The face on the other side.
    pub beside: Option<usize>,
    /// Points along it, from its start to its end.
    pub points: Vec<Vec3>,
}

/// A direction the part can run along: the faces square to it at both ends, and those along it.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// A line along it, through the middle of its faces.
    pub axis: Axis,
    /// Where the ends are along the axis.
    pub at: [f64; 2],
    /// The faces at each end.
    pub ends: [Vec<usize>; 2],
    /// The planes and cylinders along it.
    pub walls: Vec<usize>,
    /// The share of the part's area on those faces, 0 to 1.
    pub share: f64,
}

impl Run {
    /// The two points of its axis at the ends.
    #[must_use]
    pub fn stretch(&self) -> [Vec3; 2] {
        self.at
            .map(|along| self.axis.origin + self.axis.direction * along)
    }

    /// Its ends and walls, in order.
    #[must_use]
    pub fn faces(&self) -> Vec<usize> {
        let [a, b] = &self.ends;
        let mut all: Vec<usize> = a.iter().chain(b).chain(&self.walls).copied().collect();
        all.sort_unstable();
        all
    }
}

/// The directions square to a pair of the part's planes, the one that explains the most of its area
/// first, and of two that explain the same the one with the larger ends.
#[must_use]
pub fn suggest_runs(faces: &[Face], tol: &Tolerance) -> Vec<Run> {
    let mut found: Vec<(Run, f64)> = Vec::new();
    for f in faces {
        let Shape::Plane { normal, .. } = f.shape else {
            continue;
        };
        if found
            .iter()
            .any(|(r, _)| r.axis.direction.cross(normal).len() <= tol.angle)
        {
            continue;
        }
        if let Some(run) = run_along(faces, normal, tol) {
            let ends = run.ends.iter().flatten().filter_map(|&i| faces.get(i));
            let area = ends.map(|f| f.area).sum();
            found.push((run, area));
        }
    }
    ranked(found, tol.area)
}

/// `found`, each with the area of its ends, the best first.
fn ranked(mut found: Vec<(Run, f64)>, near: f64) -> Vec<Run> {
    found.sort_by(|(a, _), (b, _)| b.share.total_cmp(&a.share));
    // Those that explain as much as the best of what is left are one group: near each other is no
    // order by itself, as a run of small steps leads anywhere.
    let mut out = Vec::with_capacity(found.len());
    let mut rest = found.into_iter().peekable();
    while let Some(best) = rest.next() {
        let least = best.0.share - near;
        let mut alike = vec![best];
        while let Some(next) = rest.next_if(|(r, _)| r.share >= least) {
            alike.push(next);
        }
        alike.sort_by(|(a, x), (b, y)| y.total_cmp(x).then(b.share.total_cmp(&a.share)));
        out.extend(alike.into_iter().map(|(r, _)| r));
    }
    out
}

/// The part along `direction`; `None` without a plane square to it at each end.
#[must_use]
pub fn run_along(faces: &[Face], direction: Vec3, tol: &Tolerance) -> Option<Run> {
    let d = direction.normalized()?;
    let square: Vec<(usize, f64)> = faces
        .iter()
        .enumerate()
        .filter_map(|(i, f)| match f.shape {
            Shape::Plane { point, normal } if normal.cross(d).len() <= tol.angle => {
                Some((i, point.dot(d)))
            }
            _ => None,
        })
        .collect();
    let [low, high] = reach(square.iter().map(|(_, at)| *at))?;
    if high - low <= tol.length {
        return None;
    }
    let walls: Vec<usize> = faces
        .iter()
        .enumerate()
        .filter(|(_, f)| along(f, d, tol))
        .map(|(i, _)| i)
        .collect();
    let ends = [low, high].map(|end| {
        square
            .iter()
            .filter(|(_, at)| (at - end).abs() <= tol.length)
            .map(|(i, _)| *i)
            .collect::<Vec<_>>()
    });
    let on: f64 = ends
        .iter()
        .flatten()
        .chain(&walls)
        .filter_map(|&i| faces.get(i))
        .map(|f| f.area)
        .sum();
    let total: f64 = faces.iter().map(|f| f.area).sum();
    let rims = ends
        .iter()
        .flatten()
        .filter_map(|&i| faces.get(i))
        .flat_map(|f| &f.rim);
    let mid = middle(&rims.copied())?;
    let origin = mid - d * mid.dot(d);
    Some(Run {
        axis: Axis::new(origin, d)?,
        at: [low, high],
        ends,
        walls,
        share: share(on, total),
    })
}

/// Whether every point is on an end of `run` or on a round wall along it: what picking faces says
/// about the direction, where any flat face is along two. A point may be `sag` of a radius inside
/// its round.
#[must_use]
pub fn holds_points(faces: &[Face], run: &Run, points: &[Vec3], tol: f64, sag: f64) -> bool {
    let d = run.axis.direction;
    // On a face at an end: in its plane, and inside the box about its edges.
    let on_end = |p: Vec3, f: &Face| {
        let of = |c: fn(Vec3) -> f64| {
            let within = |[a, b]: [f64; 2]| c(p) >= a - tol && c(p) <= b + tol;
            reach(f.rim.iter().map(|q| c(*q))).is_some_and(within)
        };
        of(|q| q.x) && of(|q| q.y) && of(|q| q.z)
    };
    points.iter().all(|p| {
        run.at.iter().zip(&run.ends).any(|(end, on)| {
            let mut on = on.iter().filter_map(|&f| faces.get(f));
            (p.dot(d) - end).abs() <= tol && on.any(|f| on_end(*p, f))
        }) || run
            .walls
            .iter()
            .any(|&w| match faces.get(w).map(|f| f.shape) {
                Some(Shape::Cylinder { origin, radius, .. }) => {
                    let off = (*p - origin).cross(d).len() - radius;
                    off <= tol && off >= -tol - sag * radius
                }
                _ => false,
            })
    })
}

/// The middle of the box about `points`.
fn middle(points: &(impl Iterator<Item = Vec3> + Clone)) -> Option<Vec3> {
    let of = |c: fn(Vec3) -> f64| reach(points.clone().map(c)).map(|[a, b]| 0.5 * (a + b));
    Some(Vec3::new(of(|p| p.x)?, of(|p| p.y)?, of(|p| p.z)?))
}

/// Whether the face is a plane or cylinder that runs along `d`.
pub(crate) fn along(f: &Face, d: Vec3, tol: &Tolerance) -> bool {
    match f.shape {
        Shape::Plane { normal, .. } => normal.dot(d).abs() <= tol.angle,
        Shape::Cylinder { axis, .. } => axis.cross(d).len() <= tol.angle,
        _ => false,
    }
}

/// What a side of the outline is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// A straight wall.
    Line,
    /// Part of a cylinder; `turn` 1 counter-clockwise from its start to its end, -1 clockwise.
    Arc {
        /// Its centre.
        centre: Vec2,
        /// Its radius.
        radius: f64,
        /// Which way round it runs.
        turn: f64,
    },
    /// A whole cylinder.
    Circle {
        /// Its centre.
        centre: Vec2,
        /// Its radius.
        radius: f64,
    },
}

/// One side of the outline, from `a` to `b`.
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    /// What it is.
    pub curve: Curve,
    /// Where it starts.
    pub a: Vec2,
    /// Where it ends.
    pub b: Vec2,
    /// Its faces, by index.
    pub faces: Vec<usize>,
}

impl Side {
    /// The counter-clockwise angle from its lower end, and how far it goes on: an arc's stretch.
    fn sweep(&self) -> Option<(f64, f64)> {
        let Curve::Arc { centre, turn, .. } = self.curve else {
            return None;
        };
        let (from, to) = if turn > 0.0 {
            (self.a, self.b)
        } else {
            (self.b, self.a)
        };
        let start = (from - centre).angle();
        Some((start, ((to - centre).angle() - start).rem_euclid(TAU)))
    }

    /// Its length.
    #[must_use]
    pub fn length(&self) -> f64 {
        match self.curve {
            Curve::Line => self.a.dist(self.b),
            Curve::Arc { radius, .. } => radius * self.sweep().map_or(0.0, |(_, on)| on),
            Curve::Circle { radius, .. } => TAU * radius,
        }
    }

    /// Whether a round side passes the angle `at` from its centre.
    pub(crate) fn passes(&self, at: f64) -> bool {
        match self.curve {
            Curve::Line => false,
            Curve::Circle { .. } => true,
            Curve::Arc { .. } => self
                .sweep()
                .is_some_and(|(start, on)| (at - start).rem_euclid(TAU) <= on),
        }
    }

    /// The middle of it, on the curve.
    #[must_use]
    pub fn middle(&self) -> Vec2 {
        match self.curve {
            Curve::Line => self.a.lerp(self.b, 0.5),
            Curve::Circle { centre, radius } => centre + Vec2::new(radius, 0.0),
            Curve::Arc { centre, radius, .. } => {
                let (start, on) = self.sweep().unwrap_or((0.0, 0.0));
                centre + Vec2::from_angle(start + 0.5 * on) * radius
            }
        }
    }

    /// It as points from its start to its end, a round one in steps of 15 degrees or less.
    #[must_use]
    pub fn drawn(&self) -> Vec<Vec2> {
        let Some((centre, radius)) = self.curve.round() else {
            return vec![self.a, self.b];
        };
        let on = match self.curve {
            Curve::Arc { turn, .. } => turn * self.sweep().map_or(0.0, |(_, on)| on),
            _ => TAU,
        };
        let from = (self.a - centre).angle();
        let steps = (on.abs() / (PI / 12.0)).ceil().max(1.0);
        (0..=steps as usize)
            .map(|i| centre + Vec2::from_angle(from + on * i as f64 / steps) * radius)
            .collect()
    }

    /// Its ends, and the points of a round side furthest along x and y.
    fn extremes(&self) -> Vec<Vec2> {
        let mut out = vec![self.a, self.b];
        if let Curve::Arc { centre, radius, .. } | Curve::Circle { centre, radius } = self.curve {
            let quarter = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
            let at = quarter.iter().map(|&(x, y)| Vec2::new(x, y));
            out.extend(
                at.filter(|q| self.passes(q.angle()))
                    .map(|q| centre + q * radius),
            );
        }
        out
    }

    /// How far `p` is from it.
    fn off(&self, p: Vec2) -> f64 {
        match self.curve {
            Curve::Line => to_segment(p, self.a, self.b),
            Curve::Circle { centre, radius } => (p.dist(centre) - radius).abs(),
            Curve::Arc { centre, radius, .. } => {
                if self.passes((p - centre).angle()) {
                    (p.dist(centre) - radius).abs()
                } else {
                    p.dist(self.a).min(p.dist(self.b))
                }
            }
        }
    }

    fn reversed(mut self) -> Side {
        std::mem::swap(&mut self.a, &mut self.b);
        if let Curve::Arc { turn, .. } = &mut self.curve {
            *turn = -*turn;
        }
        self
    }

    /// Whether both lie on one line or one round, wherever they end.
    fn on_one_with(&self, o: &Side, tol: f64) -> bool {
        match (self.curve, o.curve) {
            (Curve::Line, Curve::Line) => {
                let Some(u) = (o.b - o.a).normalized() else {
                    return false;
                };
                (self.b - self.a).dot(u) > 0.0
                    && [self.a, self.b]
                        .iter()
                        .all(|p| (*p - o.a).cross(u).abs() <= tol)
            }
            (a, b) => match (a.round(), b.round()) {
                (Some((c, r)), Some((d, s))) => c.dist(d) <= tol && (r - s).abs() <= tol,
                _ => false,
            },
        }
    }

    /// Whether both are the same side. Two arcs of one round between the same ends that turn the
    /// other way are not: together they make up the whole round.
    fn same(&self, o: &Side, tol: f64) -> bool {
        let whole = |s: &Side| matches!(s.curve, Curve::Circle { .. });
        let turn = |s: &Side| match s.curve {
            Curve::Arc { turn, .. } => turn > 0.0,
            _ => true,
        };
        whole(self) == whole(o)
            && turn(self) == turn(o)
            && self.on_one_with(o, tol)
            && (whole(self) || (self.a.dist(o.a) <= tol && self.b.dist(o.b) <= tol))
    }
}

impl Curve {
    /// A round one's centre and radius.
    #[must_use]
    pub fn round(&self) -> Option<(Vec2, f64)> {
        match *self {
            Curve::Line => None,
            Curve::Arc { centre, radius, .. } | Curve::Circle { centre, radius } => {
                Some((centre, radius))
            }
        }
    }
}

/// Why a face is not explained by the profile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// A plane square to the direction between the ends: the floor of a pocket, or a step.
    Level,
    /// A plane or cylinder neither along the direction nor square to it.
    Tilted,
    /// Neither a cylinder nor a plane.
    Kind,
    /// A wall that has this share only of the area from end to end.
    Short(f64),
}

/// The place of a side: its loop, and its place in it.
pub type At = (usize, usize);

/// The profile of a straight part.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    /// The plane of the first end, seen from outside that end's far side: the part runs along its
    /// normal. Its origin is the lower left corner of the box about the outline.
    pub frame: Plane,
    /// Where the first end and the other are along the normal, the first 0 in its own frame.
    pub reach: [f64; 2],
    /// The loops: the outer one counter-clockwise, then the inner ones clockwise.
    pub loops: Vec<Vec<Side>>,
    /// The face at each end.
    pub ends: [usize; 2],
    /// The faces it does not explain, by index.
    pub unresolved: Vec<(usize, Why)>,
}

/// What an outline reaches furthest back with along one of its axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lowest {
    /// A straight side square to the axis, by its first face.
    Wall(usize),
    /// A round one's edge, by its first face.
    Round(usize),
}

/// Why no profile could be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// No two planes square to the direction.
    NoEnds,
    /// An end is more than one face.
    Split,
    /// The edges of an end do not follow lines and arcs along the direction.
    Open,
    /// More than [`MAX_SIDES`] sides.
    Many,
}

/// Why no profile could be made, with the faces not explained.
#[derive(Clone, Debug, PartialEq)]
pub struct Unclosed {
    /// Why.
    pub why: Refused,
    /// The faces, by index.
    pub unresolved: Vec<(usize, Why)>,
}

/// The most sides an outline may have.
pub const MAX_SIDES: usize = 200;

/// What the profile says of the faces that are neither an end of `run` nor along it.
fn others(faces: &[Face], run: &Run, tol: &Tolerance) -> Vec<(usize, Why)> {
    let known = run.faces();
    faces
        .iter()
        .enumerate()
        .filter(|(i, _)| known.binary_search(i).is_err())
        .map(|(i, f)| {
            let why = match f.shape {
                Shape::Plane { normal, .. }
                    if normal.cross(run.axis.direction).len() <= tol.angle =>
                {
                    Why::Level
                }
                Shape::Plane { .. } | Shape::Cylinder { .. } => Why::Tilted,
                _ => Why::Kind,
            };
            (i, why)
        })
        .collect()
}

/// The profile of the part along `run`. `loops` gives a face's edges, loop by loop. `own` is how the
/// part itself stands: the outline's x and y are its own where its walls allow. With `frame`, the
/// profile is read in that plane instead of one of its own.
///
/// # Errors
/// Ends that are not one face each, or whose edges are not lines and arcs along the direction.
pub fn profile(
    faces: &[Face],
    loops: &dyn Fn(usize) -> Vec<Vec<Step>>,
    run: &Run,
    own: &Plane,
    frame: Option<&Plane>,
    tol: &Tolerance,
) -> Result<Profile, Unclosed> {
    let left = others(faces, run, tol);
    let refused = |why| Unclosed {
        why,
        unresolved: left.clone(),
    };
    let ([a], [b]) = (run.ends[0].as_slice(), run.ends[1].as_slice()) else {
        return Err(refused(Refused::Split));
    };
    let (mut ends, mut d) = ([*a, *b], run.axis.direction);
    let axes = match frame {
        Some(f) => *f,
        None => upright(faces, run, own).ok_or_else(|| refused(Refused::Open))?,
    };
    if axes.x.cross(axes.y).dot(d) < 0.0 {
        ends.reverse();
        d = d * -1.0;
    }
    let edges = loops(ends[0]);
    if edges.iter().map(Vec::len).sum::<usize>() > 4 * MAX_SIDES {
        return Err(refused(Refused::Many));
    }
    let start = faces.get(ends[0]).and_then(|f| f.rim.first()).copied();
    let start = start.ok_or_else(|| refused(Refused::Open))?;
    let flat = |p: Vec3| {
        let v = p - axes.origin;
        Vec2::new(v.dot(axes.x), v.dot(axes.y))
    };
    let mut read: Vec<Vec<Side>> = Vec::new();
    for one in &edges {
        read.push(sides(faces, one, &flat, tol).ok_or_else(|| refused(Refused::Open))?);
    }
    if read.iter().map(Vec::len).sum::<usize>() > MAX_SIDES {
        return Err(refused(Refused::Many));
    }
    let mut loops = in_order(read).ok_or_else(|| refused(Refused::Open))?;
    let corner = lowest(&loops).ok_or_else(|| refused(Refused::Open))?;
    let (moved, frame) = if let Some(f) = frame {
        (Vec2::new(0.0, 0.0), *f)
    } else {
        let level = (start - axes.origin).dot(d);
        let origin = axes.origin + axes.x * corner.x + axes.y * corner.y + d * level;
        (corner, Plane { origin, ..axes })
    };
    for s in loops.iter_mut().flatten() {
        (s.a, s.b) = (s.a - moved, s.b - moved);
        if let Curve::Arc { centre, .. } | Curve::Circle { centre, .. } = &mut s.curve {
            *centre -= moved;
        }
    }
    let place = |f: usize| match faces.get(f).map(|f| f.shape) {
        Some(Shape::Plane { point, .. }) => (point - frame.origin).dot(d),
        _ => 0.0,
    };
    let reach = ends.map(place);
    let mut unresolved = left;
    unresolved.extend(short(faces, run, &loops, &frame, reach, tol));
    unresolved.sort_by_key(|(i, _)| *i);
    Ok(Profile {
        frame,
        reach,
        loops,
        ends,
        unresolved,
    })
}

/// The part's own axes, turned to its longest straight wall.
fn upright(faces: &[Face], run: &Run, own: &Plane) -> Option<Plane> {
    let d = run.axis.direction;
    let axes = [own.x, own.y, own.x.cross(own.y)];
    let first = axes
        .into_iter()
        .find(|a| a.cross(d).len() > 0.5)
        .and_then(|a| (a - d * a.dot(d)).normalized())?;
    let area = |i: &usize| faces.get(*i).map_or(0.0, |f| f.area);
    let flat = run
        .walls
        .iter()
        .filter(|i| matches!(faces.get(**i).map(|f| f.shape), Some(Shape::Plane { .. })));
    let longest = flat
        .max_by(|a, b| area(a).total_cmp(&area(b)).then(b.cmp(a)))
        .and_then(|&i| faces.get(i));
    let x = match longest.map(|f| f.shape) {
        Some(Shape::Plane { normal, .. }) => {
            let across = (normal - d * normal.dot(d)).normalized()?;
            let on = d.cross(across);
            [across, across * -1.0, on, on * -1.0]
                .into_iter()
                .fold(across, |best, v| {
                    if v.dot(first) > best.dot(first) + 1e-9 {
                        v
                    } else {
                        best
                    }
                })
        }
        _ => first,
    };
    let y = d.cross(x);
    // Up as the part's own axes are: y runs the way its largest coordinate is positive.
    let largest =
        axes.iter().map(|a| y.dot(*a)).fold(
            0.0,
            |m: f64, c| {
                if c.abs() > m.abs() + 1e-9 { c } else { m }
            },
        );
    Some(Plane {
        origin: run.axis.origin,
        x,
        y: if largest < 0.0 { y * -1.0 } else { y },
    })
}

/// One loop's sides: neighbours on one line or round are one.
pub(crate) fn sides(
    faces: &[Face],
    steps: &[Step],
    flat: &dyn Fn(Vec3) -> Vec2,
    tol: &Tolerance,
) -> Option<Vec<Side>> {
    let mut out: Vec<Side> = Vec::new();
    for step in steps {
        let face = step.beside?;
        let points: Vec<Vec2> = step.points.iter().map(|p| flat(*p)).collect();
        let (a, b) = (*points.first()?, *points.last()?);
        let curve = match faces.get(face)?.shape {
            Shape::Plane { .. } => Curve::Line,
            Shape::Cylinder { origin, radius, .. } => {
                let centre = flat(origin);
                let next = points.iter().skip(1);
                let turned: f64 = points
                    .iter()
                    .zip(next)
                    .map(|(p, q)| (*p - centre).cross(*q - centre))
                    .sum();
                Curve::Arc {
                    centre,
                    radius,
                    turn: if turned < 0.0 { -1.0 } else { 1.0 },
                }
            }
            _ => return None,
        };
        let side = Side {
            curve,
            a,
            b,
            faces: vec![face],
        };
        match out.last_mut() {
            Some(last) if joined(last, &side, tol) => {
                last.b = side.b;
                last.faces.push(face);
            }
            _ => out.push(side),
        }
    }
    if out.len() > 1
        && let (Some(first), Some(last)) = (out.first(), out.last())
        && joined(last, first, tol)
        && let Some(last) = out.pop()
        && let Some(first) = out.first_mut()
    {
        first.a = last.a;
        first.faces.extend(last.faces);
    }
    for s in &mut out {
        s.faces.sort_unstable();
        s.faces.dedup();
    }
    let one = out.len() == 1;
    let first = out.first_mut()?;
    if one {
        let Curve::Arc { centre, radius, .. } = first.curve else {
            return None;
        };
        first.curve = Curve::Circle { centre, radius };
        first.b = first.a;
    }
    // Each side goes on where the last ended, along its own wall.
    let near = 4.0 * tol.length;
    let next = out.iter().cycle().skip(1);
    let closed = out.iter().zip(next).all(|(s, n)| s.b.dist(n.a) <= near);
    let true_to = out.iter().all(|s| match s.curve {
        Curve::Line => s.a.dist(s.b) > tol.length,
        Curve::Arc { centre, radius, .. } | Curve::Circle { centre, radius } => [s.a, s.b]
            .iter()
            .all(|p| (p.dist(centre) - radius).abs() <= near),
    });
    (closed && true_to).then_some(out)
}

/// Whether `b` goes on along `a`.
fn joined(a: &Side, b: &Side, tol: &Tolerance) -> bool {
    let way = match (a.curve, b.curve) {
        (Curve::Arc { turn: s, .. }, Curve::Arc { turn: t, .. }) => (s - t).abs() < 0.5,
        _ => true,
    };
    let line = matches!(a.curve, Curve::Line);
    let straight = !line || {
        let (u, v) = ((a.b - a.a).normalized(), (b.b - b.a).normalized());
        matches!((u, v), (Some(u), Some(v)) if u.cross(v).abs() <= tol.angle && u.dot(v) > 0.0)
    };
    way && straight && a.on_one_with(b, tol.length)
}

/// Twice the area a loop goes round, counter-clockwise positive.
fn turned_area(sides: &[Side]) -> f64 {
    sides
        .iter()
        .map(|s| {
            let chord = s.a.cross(s.b);
            match s.curve {
                Curve::Line => chord,
                Curve::Circle { radius, .. } => TAU * radius * radius,
                Curve::Arc { radius, turn, .. } => {
                    let on = s.sweep().map_or(0.0, |(_, on)| on);
                    chord + turn * radius * radius * (on - on.det_sin())
                }
            }
        })
        .sum()
}

/// A loop with its signed area and the middle of the box about it, in a column of such middles.
struct Placed {
    column: usize,
    at: [f64; 2],
    of: (f64, Vec<Side>),
}

/// The largest loop first and counter-clockwise, the others clockwise and from the left; each from
/// its lower left corner on.
pub(crate) fn in_order(loops: Vec<Vec<Side>>) -> Option<Vec<Vec<Side>>> {
    let mut all: Vec<(f64, Vec<Side>)> = loops.into_iter().map(|l| (turned_area(&l), l)).collect();
    let outer = all
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.0.abs().total_cmp(&b.0.abs()))
        .map(|(i, _)| i)?;
    let first = all.remove(outer);
    let place = |l: &[Side]| {
        let points = || l.iter().flat_map(Side::extremes);
        let of = |v: Option<[f64; 2]>| v.map_or(0.0, |[a, b]| 0.5 * (a + b));
        [
            of(reach(points().map(|p| p.x))),
            of(reach(points().map(|p| p.y))),
        ]
    };
    // From the left, then in columns: those within 1e-6 of a column's first are in it, and lie in
    // it from below. A comparison that called two so near equal would not be an order of all.
    let placed = all.into_iter().map(|of| Placed {
        column: 0,
        at: place(&of.1),
        of,
    });
    let mut placed: Vec<Placed> = placed.collect();
    placed.sort_by(|a, b| {
        a.at[0]
            .total_cmp(&b.at[0])
            .then(a.at[1].total_cmp(&b.at[1]))
    });
    let (mut column, mut left) = (0, f64::NEG_INFINITY);
    for l in &mut placed {
        let with_it = l.at[0] - left <= 1e-6;
        if !with_it {
            column += 1;
            left = l.at[0];
        }
        l.column = column;
    }
    placed.sort_by(|a, b| (a.column.cmp(&b.column)).then(a.at[1].total_cmp(&b.at[1])));
    let all = placed.into_iter().map(|l| l.of);
    let mut out = Vec::new();
    for (i, (area, sides)) in std::iter::once(first).chain(all).enumerate() {
        let mut sides = sides;
        let whole = matches!(
            sides.as_slice(),
            [Side {
                curve: Curve::Circle { .. },
                ..
            }]
        );
        if !whole && (area > 0.0) != (i == 0) {
            sides = sides.into_iter().rev().map(Side::reversed).collect();
        }
        let low = sides
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (a.a.x + a.a.y).total_cmp(&(b.a.x + b.a.y)))
            .map(|(i, _)| i)?;
        sides.rotate_left(low);
        out.push(sides);
    }
    Some(out)
}

pub(crate) fn lowest(loops: &[Vec<Side>]) -> Option<Vec2> {
    let points = || loops.iter().flatten().flat_map(Side::extremes);
    Some(Vec2::new(
        reach(points().map(|p| p.x))?[0],
        reach(points().map(|p| p.y))?[0],
    ))
}

/// The walls that do not run from end to end, or that no side of the outline is on.
fn short(
    faces: &[Face],
    run: &Run,
    loops: &[Vec<Side>],
    frame: &Plane,
    ends: [f64; 2],
    tol: &Tolerance,
) -> Vec<(usize, Why)> {
    let up = frame.x.cross(frame.y);
    let long = ends[1] - ends[0];
    let mut out = Vec::new();
    let mut on: Vec<usize> = Vec::new();
    // Two sides can lie on one face, as beside a notch: they share its area.
    let all: Vec<&Side> = loops.iter().flatten().collect();
    let mut done = vec![false; all.len()];
    for i in 0..all.len() {
        if done.get(i).copied().unwrap_or(true) {
            continue;
        }
        let mut group: Vec<usize> = all.get(i).map(|s| s.faces.clone()).unwrap_or_default();
        let mut length = 0.0;
        loop {
            let before = length;
            for (s, seen) in all.iter().zip(done.iter_mut()) {
                if !*seen && s.faces.iter().any(|f| group.contains(f)) {
                    *seen = true;
                    length += s.length();
                    group.extend(&s.faces);
                }
            }
            if length == before {
                break;
            }
        }
        group.sort_unstable();
        group.dedup();
        let of = || group.iter().filter_map(|&f| faces.get(f));
        let area: f64 = of().map(|f| f.area).sum();
        let covered = share(area, length * long);
        let rim = reach(
            of().flat_map(|f| &f.rim)
                .map(|p| (*p - frame.origin).dot(up)),
        );
        let through = rim.is_some_and(|[a, b]| {
            (a - ends[0]).abs() <= tol.length && (b - ends[1]).abs() <= tol.length
        });
        // An area that is no number explains nothing.
        let explained = through && (covered - 1.0).abs() <= tol.area;
        if !explained {
            let share = if covered.is_finite() {
                covered.min(1.0)
            } else {
                0.0
            };
            out.extend(group.iter().map(|&f| (f, Why::Short(share))));
        }
        on.extend(group);
    }
    on.sort_unstable();
    let missed = run.walls.iter().filter(|w| on.binary_search(w).is_err());
    out.extend(missed.map(|&w| (w, Why::Short(0.0))));
    out
}

/// A side or an end of the part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// A side of the outline.
    Side(At),
    /// The first end (0) or the other (1).
    End(usize),
}

impl Profile {
    /// The side at `at`.
    #[must_use]
    pub fn side(&self, at: At) -> Option<&Side> {
        self.loops.get(at.0).and_then(|l| l.get(at.1))
    }

    /// Every side with its place.
    pub fn sides(&self) -> impl Iterator<Item = (At, &Side)> {
        self.loops
            .iter()
            .enumerate()
            .flat_map(|(l, sides)| sides.iter().enumerate().map(move |(k, s)| ((l, k), s)))
    }

    /// The faces of a part.
    #[must_use]
    pub fn faces(&self, part: Part) -> Vec<usize> {
        match part {
            Part::Side(at) => self.side(at).map(|s| s.faces.clone()).unwrap_or_default(),
            Part::End(k) => self.ends.get(k).map(|f| vec![*f]).unwrap_or_default(),
        }
    }

    /// How far it is from its first end to the other.
    #[must_use]
    pub fn depth(&self) -> f64 {
        self.reach[1] - self.reach[0]
    }

    /// Its size along x and y.
    #[must_use]
    pub fn size(&self) -> [f64; 2] {
        let points = || self.loops.iter().flatten().flat_map(Side::extremes);
        let of = |v: Option<[f64; 2]>| v.map_or(0.0, |[a, b]| b - a);
        [
            of(reach(points().map(|p| p.x))),
            of(reach(points().map(|p| p.y))),
        ]
    }

    /// Where its axis, through the corner its outline is measured from, comes out at each end.
    #[must_use]
    pub fn run(&self) -> [Vec3; 2] {
        let start = self.frame.origin;
        [start, start + self.direction() * self.depth()]
    }

    /// Its straight sides square to x (0) or y (1) within `tol`, each with which and where it is.
    #[must_use]
    pub fn square_sides(&self, tol: f64) -> Vec<(At, &Side, usize, f64)> {
        let lines = self.sides().filter(|(_, s)| matches!(s.curve, Curve::Line));
        lines
            .flat_map(|(at, s)| [(at, s, 0, [s.a.x, s.b.x]), (at, s, 1, [s.a.y, s.b.y])])
            .filter(|(.., [a, b])| (b - a).abs() <= tol)
            .map(|(at, s, axis, [a, _])| (at, s, axis, a))
            .collect()
    }

    /// What its outer loop reaches furthest back with along x (0) or y (1).
    #[must_use]
    pub fn lowest(&self, axis: usize) -> Option<Lowest> {
        let spread = |s: &Side| {
            let along = |p: &Vec2| if axis == 0 { p.x } else { p.y };
            reach(s.drawn().iter().map(along)).unwrap_or([f64::INFINITY, f64::NEG_INFINITY])
        };
        let outer: Vec<(&Side, [f64; 2])> = self
            .sides()
            .filter(|(at, _)| at.0 == 0)
            .map(|(_, s)| (s, spread(s)))
            .collect();
        let low = outer
            .iter()
            .map(|(_, [a, _])| *a)
            .fold(f64::INFINITY, f64::min);
        let face = |is: &dyn Fn(&Side, [f64; 2]) -> bool| {
            let there = outer.iter().filter(|(_, [a, _])| a - low <= 1e-4);
            let mut of = there.filter(|(s, at)| is(s, *at));
            of.next().and_then(|(s, _)| s.faces.first().copied())
        };
        let line = |s: &Side| matches!(s.curve, Curve::Line);
        let wall = face(&|s, [a, b]| line(s) && b - a <= 1e-4 * (1.0 + s.a.dist(s.b)));
        let round = || face(&|s, _| !line(s));
        wall.map(Lowest::Wall)
            .or_else(|| round().map(Lowest::Round))
    }

    /// A side's number among all sides, from 0.
    #[must_use]
    pub fn number(&self, at: At) -> usize {
        self.sides().take_while(|(a, _)| *a != at).count()
    }

    /// Whether a side goes further along y than along x.
    #[must_use]
    pub fn runs_up(&self, at: At) -> bool {
        self.side(at)
            .is_some_and(|s| (s.b.y - s.a.y).abs() > (s.b.x - s.a.x).abs())
    }

    /// The way the part runs from its first end.
    #[must_use]
    pub fn direction(&self) -> Vec3 {
        self.frame.x.cross(self.frame.y)
    }

    /// This profile with its loops, and the sides of each, in the order `other` has them: by where
    /// they lie. `None` if it has other loops.
    #[must_use]
    pub fn ordered_as(mut self, other: &Profile) -> Option<Profile> {
        let mut left = std::mem::take(&mut self.loops);
        if left.len() != other.loops.len() {
            return None;
        }
        for want in &other.loops {
            let off = |l: &[Side], turn: usize| -> f64 {
                let of = l.iter().cycle().skip(turn).zip(want);
                of.map(|(s, t)| s.middle().dist(t.middle())).sum()
            };
            let (_, i, turn) = left
                .iter()
                .enumerate()
                .filter(|(_, l)| l.len() == want.len())
                .flat_map(|(i, l)| (0..l.len()).map(move |turn| (i, turn, l)))
                .map(|(i, turn, l)| (off(l, turn), i, turn))
                .min_by(|a, b| a.0.total_cmp(&b.0))?;
            let mut sides = left.remove(i);
            sides.rotate_left(turn);
            self.loops.push(sides);
        }
        Some(self)
    }

    /// This profile with its faces numbered anew; `None` if one has no new number.
    #[must_use]
    pub fn renumbered(mut self, new: &dyn Fn(usize) -> Option<usize>) -> Option<Profile> {
        for s in self.loops.iter_mut().flatten() {
            s.faces = s.faces.iter().map(|f| new(*f)).collect::<Option<_>>()?;
            s.faces.sort_unstable();
        }
        let [a, b] = self.ends.map(new);
        self.ends = [a?, b?];
        Some(self)
    }

    /// The place in `other`, the same part after a change, of the side on the same faces.
    #[must_use]
    pub fn face_in(&self, at: At, other: &Profile) -> Option<At> {
        let s = self.side(at)?;
        let kind = |c: &Curve| std::mem::discriminant(c);
        other
            .sides()
            .find(|(_, t)| t.faces == s.faces && kind(&t.curve) == kind(&s.curve))
            .map(|(at, _)| at)
    }

    /// The parts one of two profiles in one frame has and the other does not.
    #[must_use]
    pub fn unmatched(&self, other: &Profile, tol: f64) -> [Vec<Part>; 2] {
        [(self, other), (other, self)].map(|(a, b)| a.without(b, tol, Side::same))
    }

    /// The parts that lie elsewhere in `after`, in the same frame: on another line, round or
    /// level. One that only ends elsewhere has not moved.
    #[must_use]
    pub fn moved(&self, after: &Profile, tol: f64) -> Vec<Part> {
        self.without(after, tol, Side::on_one_with)
    }

    fn without(&self, o: &Profile, tol: f64, same: fn(&Side, &Side, f64) -> bool) -> Vec<Part> {
        let sides = self
            .sides()
            .filter(|(_, s)| !o.sides().any(|(_, t)| same(s, t, tol)))
            .map(|(at, _)| Part::Side(at));
        let ends = self
            .reach
            .iter()
            .zip(&o.reach)
            .enumerate()
            .filter(|(_, (a, b))| (**a - **b).abs() > tol)
            .map(|(k, _)| Part::End(k));
        sides.chain(ends).collect()
    }

    /// How far a point of the plane is from the outline.
    #[must_use]
    pub fn off(&self, p: Vec2) -> f64 {
        let sides = self.loops.iter().flatten();
        sides.map(|s| s.off(p)).fold(f64::INFINITY, f64::min)
    }

    /// The outline as closed runs of points, a round side in steps of 15 degrees or less.
    #[must_use]
    pub fn drawn(&self) -> Vec<Vec<Vec2>> {
        let start = |s: &Side| {
            let mut points = s.drawn();
            points.pop();
            points
        };
        self.loops
            .iter()
            .map(|l| l.iter().flat_map(start).collect())
            .collect()
    }
}

/// What a mesh's corners show of each round side: those within `tol` of its radius, between the
/// ends and along its stretch. [`Support::land`] is the side's place among all sides.
#[must_use]
pub fn support(profile: &Profile, corners: &[Vec3], tol: f64) -> Vec<(At, Support)> {
    let f = &profile.frame;
    let up = f.x.cross(f.y);
    let seen: Vec<Vec2> = corners
        .iter()
        .map(|p| *p - f.origin)
        .filter(|v| {
            let z = v.dot(up);
            z >= profile.reach[0] - tol && z <= profile.reach[1] + tol
        })
        .map(|v| Vec2::new(v.dot(f.x), v.dot(f.y)))
        .collect();
    let of = |(land, (at, s)): (usize, (At, &Side))| {
        let (centre, radius) = s.curve.round()?;
        let (start, on) = s.sweep().unwrap_or((0.0, TAU));
        let slack = if radius > 0.0 { tol / radius } else { 0.0 };
        let (mut angles, mut squares, mut most) = (Vec::new(), 0.0, 0.0_f64);
        for p in &seen {
            let v = *p - centre;
            let miss = (v.len() - radius).abs();
            // From a little before its start, so that a corner on the start comes first.
            let angle = (v.angle() - start + slack).rem_euclid(TAU) - slack;
            if miss <= tol && angle <= on + slack {
                angles.push(angle);
                squares += miss * miss;
                most = most.max(miss);
            }
        }
        let rms = if angles.is_empty() {
            0.0
        } else {
            (squares / angles.len() as f64).sqrt()
        };
        angles.sort_by(f64::total_cmp);
        angles.dedup_by(|b, a| (*b - *a) * radius <= tol.min(1e-4 * radius));
        // A whole round goes on to its first corner again, an arc to its ends.
        let whole = matches!(s.curve, Curve::Circle { .. });
        let last = if whole {
            angles.first().map(|a| a + TAU)
        } else {
            Some(on)
        };
        let ahead = (!whole).then_some(0.0);
        let stops: Vec<f64> = ahead
            .into_iter()
            .chain(angles.iter().copied())
            .chain(last)
            .collect();
        let gap = stops
            .iter()
            .zip(stops.iter().skip(1))
            .map(|(a, b)| b - a)
            .fold(0.0, f64::max);
        let support = Support {
            land,
            directions: angles.len(),
            gap: if angles.is_empty() { on } else { gap },
            rms,
            most,
        };
        Some((at, support))
    };
    profile.sides().enumerate().filter_map(of).collect()
}

/// A mesh cut square to the direction at one place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelCut {
    /// How far from the first end.
    pub at: f64,
    /// How far the cut runs from the outline, at most, looked at where each triangle's piece of it
    /// starts, is half way and ends; infinite for no cut.
    pub off: f64,
    /// Its length as a share of the outline's: a cut along another line of that length has it too.
    pub covered: f64,
}

/// `count` cuts evenly from end to end, the first and last half a step from the ends.
#[must_use]
pub fn level_cuts(profile: &Profile, mesh: &Triangles, count: usize) -> Vec<LevelCut> {
    let (corners, triangles) = mesh.parts();
    let f = &profile.frame;
    let up = f.x.cross(f.y);
    let whole: f64 = profile.sides().map(|(_, s)| s.length()).sum();
    let [low, high] = profile.reach;
    let cut = |i: usize| {
        let at = (high - low) * (i as f64 + 0.5) / count as f64;
        let height = |p: Vec3| (p - f.origin).dot(up) - low - at;
        let flat = |p: Vec3| Vec2::new((p - f.origin).dot(f.x), (p - f.origin).dot(f.y));
        let (mut off, mut long) = (f64::NEG_INFINITY, 0.0);
        for t in triangles {
            let Some([a, b, c]) = corner_points(corners, *t) else {
                continue;
            };
            let crossing = |p: Vec3, q: Vec3| {
                let (h, k) = (height(p), height(q));
                ((h < 0.0) != (k < 0.0)).then(|| flat(p + (q - p) * (h / (h - k))))
            };
            let mut ends = [crossing(a, b), crossing(b, c), crossing(c, a)]
                .into_iter()
                .flatten();
            let (Some(p), Some(q)) = (ends.next(), ends.next()) else {
                continue;
            };
            off = [p, p.lerp(q, 0.5), q]
                .into_iter()
                .map(|p| profile.off(p))
                .fold(off, f64::max);
            long += p.dist(q);
        }
        LevelCut {
            at,
            off: if long > 0.0 { off } else { f64::INFINITY },
            covered: share(long, whole),
        }
    };
    (0..count).map(cut).collect()
}

#[cfg(test)]
#[path = "prism_tests.rs"]
pub(crate) mod tests;
