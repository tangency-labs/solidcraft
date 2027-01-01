//! Thin walls between others, or from one to a floor, as a rib leaves them: two flat sides that run
//! beside each other or lean by one angle, with a flat top between them, or an edge that runs down
//! from a wall to a floor. Several of one thickness and height stand together, crossing or side by
//! side.
//!
//! A rib's sketch is the line along the middle of its top. Where it ends is hidden in what it runs
//! to, so each end is drawn on into that, as far as there is room behind the joint all the way
//! down.

use std::f64::consts::FRAC_PI_6;

use cad_values::{Loop2, Plane, Seg2, Vec2, Vec3};

use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::prism::Step;
use crate::shell::{Shell, meet, radial, slack};
use crate::turned::{Shape, Tolerance, reach};
use crate::vec_geom::{Vec2Geom, Vec3Geom};

impl Shape {
    /// How far along `way` from `p` the line there crosses it, at most twice.
    #[must_use]
    pub fn crossings(&self, p: Vec3, way: Vec3) -> Vec<f64> {
        let twice = |a: f64, b: f64, c: f64| -> Vec<f64> {
            if a.abs() <= 1e-12 {
                return if b.abs() > 1e-12 {
                    vec![-c / (2.0 * b)]
                } else {
                    Vec::new()
                };
            }
            let under = b * b - a * c;
            if under < 0.0 {
                return Vec::new();
            }
            let root = under.sqrt();
            vec![(-b - root) / a, (-b + root) / a]
        };
        match *self {
            Shape::Plane { point, normal } => {
                let toward = normal.dot(way);
                if toward.abs() > 1e-9 {
                    vec![(point - p).dot(normal) / toward]
                } else {
                    Vec::new()
                }
            }
            Shape::Cylinder {
                origin,
                axis,
                radius,
                ..
            } => {
                let across = |v: Vec3| v - axis * v.dot(axis);
                let (from, on) = (across(p - origin), across(way));
                twice(on.len2(), from.dot(on), from.len2() - radius * radius)
            }
            Shape::Cone {
                apex,
                axis,
                half_angle,
                ..
            } => {
                let (from, cos) = (p - apex, half_angle.det_cos());
                let (up, on) = (from.dot(axis), way.dot(axis));
                let all = twice(
                    way.len2() * cos * cos - on * on,
                    from.dot(way) * cos * cos - up * on,
                    from.len2() * cos * cos - up * up,
                );
                all.into_iter().filter(|t| up + on * t > 0.0).collect()
            }
            Shape::Sphere { centre, radius, .. } => {
                let from = p - centre;
                twice(way.len2(), from.dot(way), from.len2() - radius * radius)
            }
            Shape::Torus { .. } | Shape::Other => Vec::new(),
        }
    }
}

impl Shell {
    /// How far along `way` from `p`, inside the part, the part ends; `None` where no face that is
    /// known is in the way.
    #[must_use]
    pub fn ends_after(&self, p: Vec3, way: Vec3, tol: &Tolerance) -> Option<f64> {
        let mut first: Option<f64> = None;
        for f in 0..self.faces.len() {
            let shape = self.shape(f);
            for t in shape.crossings(p, way) {
                let at = p + way * t;
                let out = shape.normal_at(at).is_some_and(|n| n.dot(way) > 0.0);
                if t > tol.length
                    && out
                    && first.is_none_or(|least| t < least)
                    && self.holds(f, at, 2.0 * tol.length)
                {
                    first = Some(t);
                }
            }
        }
        first
    }
}

/// One thin wall.
#[derive(Clone, Debug, PartialEq)]
pub struct Wall {
    /// A face of each side.
    pub sides: [usize; 2],
    /// The line along the middle of its top, drawn on at each end into what it runs to.
    pub line: [Vec3; 2],
    /// The flat face it ends with where it runs to nothing.
    pub free: [Option<usize>; 2],
    /// Out of its first side, square to the way up.
    pub across: Vec3,
    /// Where its sides end along the line, before it is drawn on.
    span: [f64; 2],
}

/// The axis of a sketch a line runs along.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runs {
    /// The sketch's x axis.
    AlongX,
    /// Its y axis.
    AlongY,
    /// Neither.
    Askew,
}

impl Wall {
    /// Whether its line ends, at its start or with `k` 1 at its end, on that of `other`.
    #[must_use]
    pub fn ends_at(&self, k: usize, other: &Wall, near: f64) -> bool {
        let [a, b] = other.line;
        let Some((&p, way)) = self.line.get(k).zip((b - a).normalized()) else {
            return false;
        };
        let along = (p - a).dot(way);
        along > -near && along < a.dist(b) + near && p.dist(a + way * along) <= near
    }

    /// Which axis of the sketch plane `on` its line runs along, within `near`.
    #[must_use]
    pub fn runs(&self, on: &Plane, near: f64) -> Runs {
        let [a, b] = self.line.map(|p| on.to_local(p));
        if (a.x - b.x).abs() <= near {
            Runs::AlongY
        } else if (a.y - b.y).abs() <= near {
            Runs::AlongX
        } else {
            Runs::Askew
        }
    }
}

/// Thin walls of one thickness with their tops at one height.
#[derive(Clone, Debug, PartialEq)]
pub struct Ribs {
    /// The way out of the part, square to their tops.
    pub up: Vec3,
    /// A face of their tops, and where that is along `up`.
    pub top: usize,
    /// Where their tops are along `up`.
    pub level: f64,
    /// How thick they are at the top.
    pub thickness: f64,
    /// How far each side leans, radians: they are thicker at the foot.
    pub lean: f64,
    /// Whether their top goes on into that of what they run to: then only their sides are theirs.
    pub flush: bool,
    /// The walls.
    pub walls: Vec<Wall>,
    /// Their faces, by index.
    pub faces: Vec<usize>,
}

/// The room a wall takes up between what it runs to and the floor it stands on: an outline drawn on
/// a plane halfway between its sides.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    /// Halfway between its sides, with the way up as its y.
    pub plane: Plane,
    /// The outline on it: along the foot, then back along the top.
    pub outline: Loop2,
    /// As far out of that plane on each side, at its foot.
    pub half: f64,
    /// Where its sides lean, what it is seen along: that outline, and how far on it goes.
    pub along: Option<(Plane, Loop2, f64)>,
    /// Without the upright round things it runs to: the middle of the foot, the way up with the
    /// height as its length, and the radius.
    pub without: Vec<(Vec3, Vec3, f64)>,
}

/// A thin wall from one to a floor with an edge that runs down between them.
#[derive(Clone, Debug, PartialEq)]
pub struct Gusset {
    /// A face of each side.
    pub sides: [usize; 2],
    /// How thick it is.
    pub thickness: f64,
    /// Out of the first side: square to the plane its edge is drawn on.
    pub across: Vec3,
    /// Its edge's corners in the plane halfway between its sides, from one face it runs to to the
    /// other.
    pub line: Vec<Vec3>,
    /// The way its edge looks, in the plane that is drawn on.
    pub out: Vec3,
    /// The flat faces of its edge, one for each piece of the line.
    pub over: Vec<usize>,
    /// The two faces it runs to.
    pub held: [usize; 2],
    /// Its faces, by index.
    pub faces: Vec<usize>,
}

fn renumber(faces: &[usize], new: &dyn Fn(usize) -> Option<usize>) -> Option<Vec<usize>> {
    faces.iter().map(|&f| new(f)).collect()
}

fn both(faces: [usize; 2], new: &dyn Fn(usize) -> Option<usize>) -> Option<[usize; 2]> {
    Some([new(faces[0])?, new(faces[1])?])
}

impl Ribs {
    /// It with its faces numbered by `new`.
    #[must_use]
    pub fn renumbered(self, new: &dyn Fn(usize) -> Option<usize>) -> Option<Ribs> {
        let wall = |w: Wall| {
            Some(Wall {
                sides: both(w.sides, new)?,
                free: w.free.map(|f| f.and_then(new)),
                ..w
            })
        };
        Some(Ribs {
            top: new(self.top)?,
            walls: self.walls.into_iter().map(wall).collect::<Option<_>>()?,
            faces: renumber(&self.faces, new)?,
            ..self
        })
    }

    /// Whether the part goes on over the whole of one of them too, as over a shelf between two walls.
    #[must_use]
    pub fn covered(&self, shell: &Shell, tol: &Tolerance) -> bool {
        const PLACES: u8 = 16;
        self.walls.iter().any(|w| {
            let [a, b] = w.line;
            (0..=PLACES).all(|k| {
                let p = a + (b - a) * (f64::from(k) / f64::from(PLACES));
                shell.ends_after(p, self.up, tol).is_some()
            })
        })
    }

    /// Where the flat floor they all stand on is along `up`; `None` where they stand on floors at
    /// several heights, or on none.
    #[must_use]
    pub fn floor(&self, shell: &Shell, tol: &Tolerance) -> Option<f64> {
        let under = |side: usize| -> Vec<f64> {
            let beside = shell.beside(&shell.patch(side, tol)).into_iter();
            let at = beside.filter_map(|n| match shell.shape(n) {
                Shape::Plane { point, normal } if normal.cross(self.up).len() <= slack(tol) => {
                    Some(point.dot(self.up))
                }
                _ => None,
            });
            at.filter(|at| *at < self.level - tol.length).collect()
        };
        let mut all = Vec::new();
        for side in self.walls.iter().flat_map(|w| w.sides) {
            let own = under(side);
            if own.is_empty() {
                return None;
            }
            all.extend(own);
        }
        let [low, high] = reach(all.into_iter())?;
        (high - low <= 2.0 * tol.length).then_some(0.5 * (low + high))
    }

    /// What each wall fills, where it runs straight to flat walls or upright round ones and stands
    /// on a flat floor, whose rounds it may run into.
    #[must_use]
    pub fn rooms(&self, shell: &Shell, tol: &Tolerance) -> Option<Vec<Room>> {
        self.walls
            .iter()
            .map(|w| self.room(shell, w, tol))
            .collect()
    }

    /// The faces of the sides of `w`: several where another wall crosses it.
    fn sides_of<'a>(
        &'a self,
        shell: &'a Shell,
        w: &'a Wall,
        way: Vec3,
        tol: &'a Tolerance,
    ) -> impl Iterator<Item = usize> + 'a {
        self.faces.iter().copied().filter(move |&f| {
            let on = |&s: &usize| shell.shape(f).same_as(&shell.shape(s), tol);
            let middle = || shell.reach(&[f], way).map(|[lo, hi]| 0.5 * (lo + hi));
            w.sides.iter().any(on) && middle().is_some_and(|m| m > w.span[0] && m < w.span[1])
        })
    }

    fn room(&self, shell: &Shell, w: &Wall, tol: &Tolerance) -> Option<Room> {
        if self.lean < -slack(tol) || w.free != [None, None] {
            return None;
        }
        let way = (w.line[1] - w.line[0]).normalized()?;
        let on = w.line[0] - way * w.line[0].dot(way);
        let middle = 0.5 * (w.span[0] + w.span[1]);
        let mut floor: Option<f64> = None;
        // What it runs to at each end: the last of them, where another wall crosses it.
        let mut ends: [Option<(f64, Shape)>; 2] = [None, None];
        // The round between that and the floor: its centre, and its radius.
        let mut rounds: [Option<(Vec3, f64)>; 2] = [None, None];
        for f in self.sides_of(shell, w, way, tol) {
            for step in shell.steps(f) {
                let n = step.beside?;
                let at = reach(step.points.iter().map(|p| p.dot(way)))?;
                let at = 0.5 * (at[0] + at[1]);
                let far = usize::from(at > middle);
                let shape = shell.shape(n);
                match shape {
                    Shape::Plane { point, normal } if normal.cross(self.up).len() <= slack(tol) => {
                        let at = point.dot(self.up);
                        if (at - self.level).abs() <= tol.length {
                            continue;
                        }
                        if floor.is_some_and(|f| (f - at).abs() > tol.length) {
                            return None;
                        }
                        floor = Some(at);
                        continue;
                    }
                    Shape::Plane { normal, .. } if normal.dot(w.across).abs() <= slack(tol) => {}
                    Shape::Cylinder { axis, outward, .. }
                        if outward && axis.cross(self.up).len() <= slack(tol) => {}
                    Shape::Cylinder {
                        origin,
                        axis,
                        radius,
                        outward: false,
                    } if axis.cross(w.across).len() <= slack(tol) => {
                        *rounds.get_mut(far)? = Some((origin, radius));
                        continue;
                    }
                    _ => return None,
                }
                let end = ends.get_mut(far)?;
                let further = end.is_none_or(|(a, _)| (at - a) * (at - middle) > 0.0);
                if further {
                    *end = Some((at, shape));
                }
            }
        }
        let low = floor?;
        let high = self.level - low;
        let mut without = Vec::new();
        let mut reached = [[0.0; 2]; 2];
        for ((end, to), drawn) in ends.iter().zip(&mut reached).zip(w.line) {
            *to = match (*end)?.1 {
                shape @ Shape::Plane { .. } => {
                    let at = |h: f64| {
                        shape
                            .crossings(on + self.up * (h - high), way)
                            .first()
                            .copied()
                    };
                    [at(0.0)?, at(high)?]
                }
                Shape::Cylinder { origin, radius, .. } => {
                    let foot = origin + self.up * (low - origin.dot(self.up));
                    without.push((foot, self.up * high, radius));
                    [drawn.dot(way); 2]
                }
                _ => return None,
            };
        }
        let [[low_a, high_a], [low_b, high_b]] = reached;
        if low_a >= low_b || high_a >= high_b || high <= tol.length {
            return None;
        }
        let round = |k: usize| {
            let (centre, radius) = rounds.get(k).copied().flatten()?;
            Some((
                Vec2::new(centre.dot(way), centre.dot(self.up) - low),
                radius,
            ))
        };
        let outline = outlined(
            [[low_a, high_a], [low_b, high_b]],
            high,
            [round(0), round(1)],
            tol,
        )?;
        let origin = on - self.up * high;
        let out = high * self.lean.det_sin() / self.lean.det_cos();
        let (top, foot) = (0.5 * self.thickness, 0.5 * self.thickness + out);
        let (from, to) = (low_a.min(high_a), low_b.max(high_b));
        let along = (self.lean > slack(tol)).then(|| {
            let corners = [(-foot, 0.0), (foot, 0.0), (top, high), (-top, high)];
            let section = Loop2::polygon(&corners.map(|(x, y)| Vec2::new(x, y)));
            let plane = Plane {
                origin: origin + way * from,
                x: self.up.cross(way),
                y: self.up,
            };
            (plane, section, to - from)
        });
        Some(Room {
            plane: Plane {
                origin,
                x: way,
                y: self.up,
            },
            outline,
            half: if along.is_some() { foot } else { top },
            along,
            without,
        })
    }

    /// Each wall on its own, for where they cannot come off together.
    #[must_use]
    pub fn each(&self, shell: &Shell, tol: &Tolerance) -> Vec<Ribs> {
        if self.walls.len() < 2 {
            return Vec::new();
        }
        let one = |w: &Wall| {
            let sides = w.sides.iter().flat_map(|&s| shell.patch(s, tol));
            let mut faces: Vec<usize> = sides.chain(w.free.iter().flatten().copied()).collect();
            if self.flush {
                return Some(Ribs {
                    walls: vec![w.clone()],
                    faces,
                    ..self.clone()
                });
            }
            let tops = |f: &usize| {
                let beside = shell.beside(&[*f]);
                w.sides.iter().all(|s| beside.contains(s))
            };
            let tops: Vec<usize> = self.faces.iter().copied().filter(tops).collect();
            let top = tops.iter().copied().find(|f| !faces.contains(f))?;
            faces.extend(tops);
            faces.sort_unstable();
            faces.dedup();
            Some(Ribs {
                top,
                walls: vec![w.clone()],
                faces,
                ..self.clone()
            })
        };
        self.walls.iter().filter_map(one).collect()
    }
}

impl Gusset {
    /// Whether its edge looks to the left of the line it is drawn by, on `sheet`.
    #[must_use]
    pub fn looks_left(&self, sheet: &Plane) -> bool {
        let out = sheet.dir_to_local(self.out);
        let ends = self.line.iter().take(2).map(|p| sheet.to_local(*p));
        matches!(ends.collect::<Vec<_>>().as_slice(), [a, b] if (*b - *a).cross(out) > 0.0)
    }

    /// It with its faces numbered by `new`.
    #[must_use]
    pub fn renumbered(self, new: &dyn Fn(usize) -> Option<usize>) -> Option<Gusset> {
        Some(Gusset {
            sides: both(self.sides, new)?,
            over: renumber(&self.over, new)?,
            held: both(self.held, new)?,
            faces: renumber(&self.faces, new)?,
            ..self
        })
    }
}

/// The outline of a wall `high` above its foot, whose ends are each at one place there and at one at
/// its top, with the rounds there are between its foot and its ends. `None` where one does not go
/// over into both.
fn outlined(
    ends: [[f64; 2]; 2],
    high: f64,
    rounds: [Option<(Vec2, f64)>; 2],
    tol: &Tolerance,
) -> Option<Loop2> {
    let mut feet = Vec::new();
    for ([low, top], round) in ends.into_iter().zip(rounds) {
        let (foot, head) = (Vec2::new(low, 0.0), Vec2::new(top, high));
        let Some((centre, radius)) = round else {
            feet.push((foot, foot, None));
            continue;
        };
        let up = (head - foot).normalized()?;
        let on = foot + up * (centre - foot).dot(up);
        let touches = |d: f64| (d - radius).abs() <= 2.0 * tol.length;
        if !touches(centre.y) || !touches(centre.dist(on)) {
            return None;
        }
        feet.push((Vec2::new(centre.x, 0.0), on, Some((centre, radius))));
    }
    let [(a, a_up, a_round), (b, b_up, b_round)] = feet[..] else {
        return None;
    };
    let down = 1.5 * std::f64::consts::PI;
    // Anticlockwise, each about its centre.
    let arc = |centre: Vec2, radius: f64, from: f64, to: f64| {
        let (start, sweep) = (from, (to - from).rem_euclid(2.0 * std::f64::consts::PI));
        Seg2::Arc {
            center: centre,
            radius,
            start,
            sweep,
        }
    };
    let angle = |p: Vec2| p.y.det_atan2(p.x);
    let [a_top, b_top] = ends.map(|e| Vec2::new(e[1], high));
    let mut segs = vec![Seg2::Line { a, b }];
    segs.extend(b_round.map(|(c, r)| arc(c, r, down, angle(b_up - c))));
    segs.extend([
        Seg2::Line { a: b_up, b: b_top },
        Seg2::Line { a: b_top, b: a_top },
        Seg2::Line { a: a_top, b: a_up },
    ]);
    segs.extend(a_round.map(|(c, r)| arc(c, r, angle(a_up - c), down)));
    Some(Loop2 { segs })
}

/// The side of a wall that falls away from its top, over one or more faces.
struct Side {
    /// Level out of the wall.
    out: Vec3,
    lean: f64,
    /// How far out it is at the top.
    place: f64,
    faces: Vec<usize>,
    /// The points of its edges with the top.
    points: Vec<Vec3>,
}

/// What is at the edge of a flat face.
#[derive(Default)]
struct Falling {
    /// The flat sides that fall away from it.
    sides: Vec<Side>,
    /// Whether another face rises from it.
    held: bool,
    /// Whether something else falls away from it.
    odd: bool,
}

/// What falls away from the flat face `top`, and whether another face rises from it.
fn falling(shell: &Shell, top: usize, up: Vec3, tol: &Tolerance) -> Option<Falling> {
    let (mut sides, mut held, mut odd): (Vec<Side>, bool, bool) = (Vec::new(), false, false);
    for step in shell.steps(top) {
        let n = step.beside?;
        if shell.rises(top, step, tol)? {
            held = true;
            continue;
        }
        let normal = match shell.shape(n) {
            Shape::Plane { normal, .. }
                if (-slack(tol)..=FRAC_PI_6.det_sin()).contains(&normal.dot(up)) =>
            {
                normal
            }
            _ => {
                odd = true;
                continue;
            }
        };
        let lean = normal.dot(up);
        let out = radial(normal, up)?;
        let place = step.points.first()?.dot(out);
        let same = |s: &&mut Side| {
            s.out.dot(out) > 0.0
                && s.out.cross(out).len() <= slack(tol)
                && (s.place - place).abs() <= 2.0 * tol.length
                && (s.lean - lean).abs() <= slack(tol)
        };
        if let Some(s) = sides.iter_mut().find(same) {
            s.faces.push(n);
            s.points.extend(step.points.iter().copied());
        } else {
            sides.push(Side {
                out,
                lean,
                place,
                faces: vec![n],
                points: step.points.clone(),
            });
        }
    }
    Some(Falling { sides, held, odd })
}

/// The thin walls with a flat top, those of one thickness, height and lean together.
#[must_use]
pub fn ribs(shell: &Shell, tol: &Tolerance) -> Vec<Ribs> {
    let mut out: Vec<Ribs> = Vec::new();
    let tops = 0..shell.faces.len();
    for found in tops.filter_map(|top| under(shell, top, tol)) {
        let near = 2.0 * tol.length;
        let same = |r: &&mut Ribs| {
            r.flush == found.flush
                && r.up.dot(found.up) > 0.0
                && r.up.cross(found.up).len() <= slack(tol)
                && (r.level - found.level).abs() <= near
                && (r.thickness - found.thickness).abs() <= near
                && (r.lean - found.lean).abs() <= slack(tol)
        };
        if let Some(r) = out.iter_mut().find(same) {
            r.faces.extend(found.faces);
            for w in found.walls {
                add(shell, &mut r.walls, w, tol);
            }
        } else {
            out.push(found);
        }
    }
    for r in &mut out {
        r.faces.sort_unstable();
        r.faces.dedup();
    }
    // The highest first: a lower one may end at it.
    let high = |r: &Ribs| r.level - foot(shell, &r.faces, r.up).unwrap_or(r.level);
    out.sort_by(|a, b| high(b).total_cmp(&high(a)).then(a.faces.cmp(&b.faces)));
    out
}

/// Adds `w` to `walls`: to the one on the same two surfaces where it goes on from that through
/// what is between them.
fn add(shell: &Shell, walls: &mut Vec<Wall>, w: Wall, tol: &Tolerance) {
    let on = |a: usize, b: usize| shell.shape(a).same_as(&shell.shape(b), tol);
    for own in walls.iter_mut() {
        let same = on(own.sides[0], w.sides[0]) && on(own.sides[1], w.sides[1]);
        if !same {
            continue;
        }
        let Some(way) = (own.line[1] - own.line[0]).normalized() else {
            continue;
        };
        // Each drawn on into the same thing between them.
        let (first, second) = if own.span[0] <= w.span[0] {
            (own.clone(), w.clone())
        } else {
            (w.clone(), own.clone())
        };
        let gap = second.span[0] - first.span[1];
        let from = first.line[0] + way * (first.span[1] - first.line[0].dot(way) - tol.length);
        let through = first.free[1].is_none()
            && second.free[0].is_none()
            && shell
                .ends_after(from, way, tol)
                .is_none_or(|t| t >= gap - 2.0 * tol.length);
        if through {
            own.line = [first.line[0], second.line[1]];
            own.free = [first.free[0], second.free[1]];
            own.span = [first.span[0], second.span[1]];
            return;
        }
    }
    walls.push(w);
}

/// The lowest point of `faces` along `up`.
fn foot(shell: &Shell, faces: &[usize], up: Vec3) -> Option<f64> {
    shell.reach(faces, up).map(|r| r[0])
}

/// The thin walls that the flat face `top` lies on.
fn under(shell: &Shell, top: usize, tol: &Tolerance) -> Option<Ribs> {
    let Shape::Plane { normal: up, .. } = shell.shape(top) else {
        return None;
    };
    let Falling { sides, held, odd } = falling(shell, top, up, tol)?;
    if !held || odd || sides.len() < 2 {
        return upright(shell, top, sides, tol);
    }
    thin(shell, top, &sides, false, tol).or_else(|| upright(shell, top, sides, tol))
}

/// Of `sides` of the flat face `top` those that go straight down to something, where that is the top
/// of more than thin walls.
fn upright(shell: &Shell, top: usize, sides: Vec<Side>, tol: &Tolerance) -> Option<Ribs> {
    let stands = |s: &Side| {
        let rises = |&f: &usize| {
            let mut steps = shell.steps(f).filter(|s| s.beside != Some(top));
            steps.all(|s| shell.rises(f, s, tol) == Some(true))
        };
        s.lean.abs() <= slack(tol) && s.faces.iter().all(rises)
    };
    let sides: Vec<Side> = sides.into_iter().filter(stands).collect();
    thin(shell, top, &sides, true, tol)
}

/// The thin walls between `sides` of the flat face `top`; `flush` where that goes on into something
/// else.
fn thin(shell: &Shell, top: usize, sides: &[Side], flush: bool, tol: &Tolerance) -> Option<Ribs> {
    let Shape::Plane { point, normal: up } = shell.shape(top) else {
        return None;
    };
    let level = point.dot(up);
    let near = 2.0 * tol.length;
    // The other side of each: the nearest that faces away from it with the top between them.
    let mut pairs: Vec<(usize, usize, f64, [f64; 2])> = Vec::new();
    for (i, a) in sides.iter().enumerate() {
        let way = up.cross(a.out);
        let span = reach(a.points.iter().map(|p| p.dot(way)))?;
        let other = sides.iter().enumerate().filter_map(|(j, b)| {
            let facing = a.out.dot(b.out) < 0.0 && a.out.cross(b.out).len() <= slack(tol);
            let apart = a.place + b.place;
            let reaches = reach(b.points.iter().map(|p| p.dot(way)))?;
            let (lo, hi) = (span[0].max(reaches[0]), span[1].min(reaches[1]));
            let middle = a.out * (a.place - 0.5 * apart) + way * (0.5 * (lo + hi)) + up * level;
            let between = apart > near && hi - lo > near && shell.holds(top, middle, 1e-6);
            (facing && between && (a.lean - b.lean).abs() <= slack(tol)).then_some((
                j,
                apart,
                [span[0].min(reaches[0]), span[1].max(reaches[1])],
            ))
        });
        if let Some((j, apart, span)) = other.min_by(|a, b| a.1.total_cmp(&b.1))
            && i < j
        {
            pairs.push((i, j, apart, span));
        }
    }
    let thickness = pairs.iter().map(|p| p.2).fold(f64::INFINITY, f64::min);
    let (thin, rest): (Vec<_>, Vec<_>) = pairs
        .into_iter()
        .partition(|p| p.2 <= thickness + near && p.3[1] - p.3[0] >= 1.5 * p.2);
    if thin.is_empty() {
        return None;
    }
    // Another side can only be where one of them ends in the open.
    let used: Vec<usize> = thin.iter().flat_map(|p| [p.0, p.1]).collect();
    let open: Vec<usize> = (0..sides.len()).filter(|i| !used.contains(i)).collect();
    drop(rest);
    let lean = sides.get(thin.first()?.0)?.lean;
    let mut faces = if flush {
        Vec::new()
    } else {
        shell.patch(top, tol)
    };
    for i in &used {
        faces.extend(sides.get(*i)?.faces.iter().copied());
    }
    let low = foot(shell, &faces, up)?;
    if level - low < 0.5 * thickness {
        return None;
    }
    let mut walls = Vec::new();
    let mut ended = Vec::new();
    for (i, j, _, span) in thin {
        let (a, b) = (sides.get(i)?, sides.get(j)?);
        if (a.lean - lean).abs() > slack(tol) {
            return None;
        }
        let way = up.cross(a.out);
        let middle = a.out * (a.place - 0.5 * thickness) + up * level;
        let mut free = [None, None];
        let mut ends = [0.0; 2];
        for (end, sign) in [(0, -1.0), (1, 1.0)] {
            let out = way * sign;
            let at = span.get(end).copied()? * sign;
            let here = |k: &&usize| {
                sides.get(**k).is_some_and(|s| {
                    s.out.dot(out) > 1.0 - slack(tol)
                        && (s.place - at).abs() <= near
                        && s.lean.abs() <= slack(tol)
                        && s.points
                            .iter()
                            .any(|p| (p.dot(a.out) - a.place).abs() <= near)
                })
            };
            let place = if let Some(k) = open.iter().find(here) {
                let face = *sides.get(*k)?.faces.first()?;
                ended.push(*k);
                faces.push(face);
                *free.get_mut(end)? = Some(face);
                at
            } else {
                let own = [&a.faces, &b.faces];
                into(
                    shell,
                    &Joint {
                        own,
                        top: (!flush).then_some(top),
                        up,
                        out,
                        middle,
                        across: a.out * (0.49 * thickness),
                        heights: [low, level],
                        at,
                        thickness,
                    },
                    tol,
                )?
            };
            *ends.get_mut(end)? = place * sign;
        }
        walls.push(Wall {
            sides: [*a.faces.first()?, *b.faces.first()?],
            line: ends.map(|s| middle + way * s),
            free,
            across: a.out,
            span,
        });
    }
    if !flush && open.iter().any(|k| !ended.contains(k)) || flush && !ended.is_empty() {
        return None;
    }
    // Nothing of a side goes on past what stands there.
    let apart = |&f: &usize| {
        shell.steps(f).all(|s| {
            s.beside.is_some_and(|n| {
                n == top || faces.contains(&n) || shell.rises(f, s, tol) == Some(true)
            })
        })
    };
    if !faces.iter().all(apart) {
        return None;
    }
    let mut own: Vec<Wall> = Vec::new();
    for w in walls {
        add(shell, &mut own, w, tol);
    }
    Some(Ribs {
        up,
        top,
        level,
        thickness,
        lean: lean.max(0.0).det_asin(),
        flush,
        walls: own,
        faces,
    })
}

/// Where a wall meets what it runs to.
struct Joint<'a> {
    /// The faces of its two sides.
    own: [&'a Vec<usize>; 2],
    /// Its top, where that is its own.
    top: Option<usize>,
    up: Vec3,
    /// The way it runs there.
    out: Vec3,
    /// A point of the middle of its top, at 0 along `out`.
    middle: Vec3,
    /// From there almost to one of its sides.
    across: Vec3,
    /// Its foot and its top.
    heights: [f64; 2],
    /// Where its sides end.
    at: f64,
    thickness: f64,
}

/// How far to draw a wall's line on: to where it is within what it runs to over its whole height,
/// half way through that, or as far as the wall is thick.
fn into(shell: &Shell, j: &Joint<'_>, tol: &Tolerance) -> Option<f64> {
    let Joint {
        own,
        top,
        up,
        out,
        middle,
        across,
        heights: [low, high],
        at,
        thickness,
    } = *j;
    // The edges of its sides with what rises there.
    let (mut deepest, mut round) = (at, Vec::new());
    // Its top may be that of other walls too: what those run along is not what it ends at.
    let wide = across.len() * (0.5 * thickness + 2.0 * tol.length);
    let its = |s: &&Step| {
        s.points
            .iter()
            .all(|p| (*p - middle).dot(across).abs() <= wide)
    };
    for &f in own.into_iter().flatten().chain(&top) {
        for s in shell.steps(f).filter(|s| Some(f) != top || its(s)) {
            let Some(n) = s.beside else { continue };
            let square = matches!(shell.shape(n), Shape::Plane { normal, .. }
                if normal.cross(up).len() <= slack(tol));
            let ends_here = s.points.iter().any(|p| p.dot(out) > at - thickness);
            if square || !ends_here || own.iter().any(|o| o.contains(&n)) || Some(n) == top {
                continue;
            }
            deepest = s.points.iter().map(|p| p.dot(out)).fold(deepest, f64::max);
            if !matches!(shell.shape(n), Shape::Plane { .. }) && !round.contains(&n) {
                round.push(n);
            }
        }
    }
    let heights = [high, 0.5 * (low + high), low].map(|h| {
        let in_it = (high - low) * 1e-3;
        h.clamp(low + in_it, high - in_it)
    });
    let starts = heights.iter().flat_map(|h| {
        let on = middle + up * (h - high);
        [on - across, on, on + across]
    });
    let mut least = f64::INFINITY;
    for p in starts {
        // Into a hollow round the middle goes further than the sides.
        for &n in &round {
            let met = shell.shape(n).crossings(p + out * at, out);
            let met = met.into_iter().filter(|t| t.abs() <= 2.0 * thickness);
            let inner = met.filter(|t| {
                let on = p + out * (at + t);
                shell
                    .shape(n)
                    .normal_at(on)
                    .is_some_and(|m| m.dot(out) < 0.0)
            });
            deepest = inner.fold(deepest, |most, t| most.max(at + t));
        }
        let from = p + out * (at - 0.5 * thickness);
        if let Some(t) = shell.ends_after(from, out, tol) {
            least = least.min(at - 0.5 * thickness + t);
        }
    }
    let room = least - deepest;
    (room > 2.0 * tol.length).then(|| deepest + (0.5 * room).min(thickness))
}

/// The thin walls whose edge runs down from a wall to a floor.
#[must_use]
pub fn gussets(shell: &Shell, tol: &Tolerance) -> Vec<Gusset> {
    let mut out: Vec<Gusset> = Vec::new();
    for f in 0..shell.faces.len() {
        if out.iter().any(|g| g.faces.contains(&f)) {
            continue;
        }
        out.extend(gusset(shell, f, tol));
    }
    out.sort_by(|a, b| (a.thickness.total_cmp(&b.thickness)).then(a.faces.cmp(&b.faces)));
    out
}

/// The gusset with the flat face `first` in its edge.
fn gusset(shell: &Shell, first: usize, tol: &Tolerance) -> Option<Gusset> {
    let flat = |f: usize| match shell.shape(f) {
        Shape::Plane { point, normal } => Some((point, normal)),
        _ => None,
    };
    let (_, out) = flat(first)?;
    // Its two sides: flat, square to it and to each other's other side.
    let beside = shell.beside(&[first]);
    let square = |&g: &usize| {
        flat(g).is_some_and(|(_, n)| {
            n.dot(out).abs() <= slack(tol)
                && shell
                    .steps(first)
                    .filter(|s| s.beside == Some(g))
                    .all(|s| shell.rises(first, s, tol) == Some(false))
        })
    };
    let near: Vec<usize> = beside.iter().copied().filter(square).collect();
    let mut found: Option<([usize; 2], f64, Vec3)> = None;
    for (i, &a) in near.iter().enumerate() {
        for &b in near.iter().skip(i + 1) {
            let ((p, n), (q, m)) = (flat(a)?, flat(b)?);
            let apart = (p - q).dot(n);
            if n.dot(m) < 0.0
                && n.cross(m).len() <= slack(tol)
                && apart > 2.0 * tol.length
                && found.is_none_or(|(_, least, _)| apart < least)
            {
                found = Some(([a, b], apart, n));
            }
        }
    }
    let (sides, thickness, across) = found?;
    // The faces that go on from it between the same sides, from one end to the other.
    let goes_on = |f: usize, known: &[usize]| -> Option<usize> {
        shell
            .steps(f)
            .filter(|s| shell.rises(f, s, tol) == Some(false))
            .filter_map(|s| s.beside)
            .find(|n| {
                let beside = shell.beside(&[*n]);
                !known.contains(n)
                    && !sides.contains(n)
                    && flat(*n).is_some_and(|(_, m)| m.dot(across).abs() <= slack(tol))
                    && sides.iter().all(|s| beside.contains(s))
            })
    };
    let mut over = vec![first];
    while let Some(n) = over.last().and_then(|&f| goes_on(f, &over)) {
        over.push(n);
    }
    over.reverse();
    while let Some(n) = over.last().and_then(|&f| goes_on(f, &over)) {
        over.push(n);
    }
    let mut faces = over.clone();
    faces.extend(sides);
    faces.sort_unstable();
    // What it stands against: everything else beside it rises from it.
    let apart = |&f: &usize| {
        shell.steps(f).all(|s| {
            s.beside
                .is_some_and(|n| faces.contains(&n) || shell.rises(f, s, tol) == Some(true))
        })
    };
    if !faces.iter().all(apart) {
        return None;
    }
    let ends = |f: usize, inner: Option<usize>| -> Option<usize> {
        let beside = shell.beside(&[f]);
        let mut others = beside
            .into_iter()
            .filter(|n| !sides.contains(n) && Some(*n) != inner);
        let one = others.next()?;
        others.next().is_none().then_some(one)
    };
    let (low, high) = (*over.first()?, *over.last()?);
    let held = if over.len() == 1 {
        let beside = shell.beside(&[low]);
        let others: Vec<usize> = beside.into_iter().filter(|n| !sides.contains(n)).collect();
        <[usize; 2]>::try_from(others).ok()?
    } else {
        [
            ends(low, over.get(1).copied())?,
            ends(high, over.iter().rev().nth(1).copied())?,
        ]
    };
    // Else it is a plate with its edge all round.
    if held[0] == held[1] || held.iter().any(|h| faces.contains(h)) {
        return None;
    }
    // Its edge in the plane halfway between its sides.
    let (p, n) = flat(sides[0])?;
    let middle = (n, p - n * (0.5 * thickness));
    let mut line = Vec::new();
    let plane = |f: usize| flat(f).map(|(p, n)| (n, p));
    for pair in over.windows(2) {
        let [a, b] = pair else { continue };
        line.push(meet([plane(*a)?, plane(*b)?, middle])?);
    }
    let corner = |own: usize, at: usize| -> Option<Vec3> {
        if let Some(other) = plane(at) {
            return meet([plane(own)?, other, middle]);
        }
        // Against a round wall: the middle of their common edge.
        let edge = shell.steps(own).find(|s| s.beside == Some(at))?;
        let points = &edge.points;
        let mid = points.get(points.len() / 2)?;
        Some(*mid - middle.0 * (*mid - middle.1).dot(middle.0))
    };
    line.insert(0, corner(low, held[0])?);
    line.push(corner(high, held[1])?);
    let long = reach(line.iter().map(|p| p.dist(*line.first().unwrap_or(p))))?;
    if long[1] < thickness {
        return None;
    }
    Some(Gusset {
        sides,
        thickness,
        across,
        line,
        out,
        over,
        held,
        faces,
    })
}

#[cfg(test)]
#[path = "ribs_tests.rs"]
mod tests;
