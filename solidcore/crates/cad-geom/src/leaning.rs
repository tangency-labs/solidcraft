//! Walls that lean by one angle against a direction, as a draft leaves them: flat ones, the cones
//! at their corners, and a cone that stands alone. What they were before the draft is known only
//! at the height where it turned them, so the two ends they run between are given with them.

use std::f64::consts::{FRAC_PI_6, TAU};

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::profile::Seg2Geom;
use crate::shell::{Shell, radial, slack};
use crate::turned::{Shape, Tolerance, reach};
use crate::vec_geom::{Vec2Geom, Vec3Geom};

/// Walls that lean by one angle.
#[derive(Clone, Debug, PartialEq)]
pub struct Leaning {
    /// The way they lean: an outer wall narrows along it, one of a cavity widens.
    pub pull: Vec3,
    /// How far they lean from it, radians.
    pub angle: f64,
    /// The flat faces square to it where they start and where they end.
    pub ends: [Option<usize>; 2],
    /// Where that is along it.
    pub at: [f64; 2],
    /// Whether they are the sides of a cavity.
    pub hollow: bool,
    /// Its faces, by index.
    pub faces: Vec<usize>,
}

impl Shape {
    /// How far a wall leans from `pull`, and whether along it or against it: the part of its
    /// outward normal along `pull`, the sine of the angle. `None` for one that leans otherwise at
    /// every point.
    #[must_use]
    pub fn lean(&self, pull: Vec3, tol: &Tolerance) -> Option<f64> {
        match *self {
            Shape::Plane { normal, .. } => Some(normal.dot(pull)),
            Shape::Cylinder { axis, .. } if axis.cross(pull).len() <= slack(tol) => Some(0.0),
            Shape::Cone {
                axis,
                half_angle,
                outward,
                ..
            } if axis.cross(pull).len() <= slack(tol) => {
                // Away from its axis and back towards its apex.
                let back = -axis.dot(pull).signum() * half_angle.det_sin();
                Some(if outward { back } else { -back })
            }
            _ => None,
        }
    }

    /// Where a flat wall is along `way` at the height `level` along `pull`, square to each other;
    /// `None` for another surface, and where it does not run square to `way`.
    #[must_use]
    pub fn place_at(&self, way: Vec3, pull: Vec3, level: f64, tol: &Tolerance) -> Option<f64> {
        let Shape::Plane { point, normal } = *self else {
            return None;
        };
        let (along, up) = (normal.dot(way), normal.dot(pull));
        let rest = (normal - way * along - pull * up).len();
        (rest <= slack(tol) && along.abs() > slack(tol))
            .then(|| point.dot(way) - up * (level - point.dot(pull)) / along)
    }

    /// A leaning wall as it is at the height `level` along `pull`: square to what it stands on
    /// there; `None` for one that does not reach it or leans otherwise.
    #[must_use]
    pub fn upright(&self, pull: Vec3, level: f64, tol: &Tolerance) -> Option<Shape> {
        match *self {
            Shape::Plane { point, normal } => {
                let out = radial(normal, pull)?;
                let (along, up) = (normal.dot(out), normal.dot(pull));
                if along <= slack(tol) {
                    return None;
                }
                let way = pull - out * (up / along);
                Some(Shape::Plane {
                    point: point + way * (level - point.dot(pull)),
                    normal: out,
                })
            }
            Shape::Cone {
                apex,
                axis,
                outward,
                ..
            } => Some(Shape::Cylinder {
                origin: apex,
                axis,
                radius: self.radius_at(pull, level, tol)?,
                outward,
            }),
            other => Some(other),
        }
    }

    /// The radius of a round wall at the height `level` along `pull`, its axis.
    #[must_use]
    pub fn radius_at(&self, pull: Vec3, level: f64, tol: &Tolerance) -> Option<f64> {
        match *self {
            Shape::Cylinder { axis, radius, .. } => {
                (axis.cross(pull).len() <= slack(tol)).then_some(radius)
            }
            Shape::Cone {
                apex,
                axis,
                half_angle,
                ..
            } => {
                let from = (level - apex.dot(pull)) * axis.dot(pull).signum();
                let wide = half_angle.det_sin() / half_angle.det_cos();
                (axis.cross(pull).len() <= slack(tol) && from > 0.0).then_some(from * wide)
            }
            _ => None,
        }
    }
}

impl Shell {
    /// Takes those of `faces` for cylinders along `pull` that are so nearly: a fitted cone turned
    /// upright still leans by what it is off.
    pub fn straighten(&mut self, faces: &[usize], pull: Vec3, tol: &Tolerance) {
        for &f in faces {
            let shape = self.shape(f);
            let Shape::Cone {
                apex,
                axis,
                outward,
                ..
            } = shape
            else {
                continue;
            };
            let Some([a, b]) = reach(self.rim(&[f]).iter().map(|p| p.dot(pull))) else {
                continue;
            };
            let ends = [a, b].map(|level| shape.radius_at(pull, level, tol));
            if let ([Some(r), Some(s)], Some(face)) = (ends, self.faces.get_mut(f))
                && (r - s).abs() <= 2.0 * tol.length
            {
                // Its apex is far off, so its axis is taken where the wall is.
                let up = (0.5 * (a + b) - apex.dot(pull)) / axis.dot(pull);
                face.shape = Shape::Cylinder {
                    origin: apex + axis * up,
                    axis: pull,
                    radius: 0.5 * (r + s),
                    outward,
                };
            }
        }
    }
}

impl Leaning {
    /// It with its faces numbered by `new`.
    #[must_use]
    pub fn renumbered(self, new: &dyn Fn(usize) -> Option<usize>) -> Option<Leaning> {
        Some(Leaning {
            faces: self
                .faces
                .iter()
                .map(|&f| new(f))
                .collect::<Option<Vec<_>>>()?,
            ends: self.ends.map(|e| e.and_then(new)),
            ..self
        })
    }

    /// The plane its end `end` lies in, seen from where the walls lean to.
    #[must_use]
    pub fn plane(&self, end: usize) -> Option<Plane> {
        Plane::from_normal(self.pull * *self.at.get(end)?, self.pull)
    }

    /// Where there is nothing else to the part: its outline at the end `end`, on the plane there.
    #[must_use]
    pub fn outline(&self, shell: &Shell, end: usize, tol: &Tolerance) -> Option<(Plane, Region2)> {
        if self.hollow || shell.faces.len() != self.faces.len() + 2 {
            return None;
        }
        let ([Some(_), Some(_)], Some(Some(face))) = (self.ends, self.ends.get(end).copied())
        else {
            return None;
        };
        let (on, level) = (self.plane(end)?, *self.at.get(end)?);
        let [edges] = shell.loops.get(face)?.as_slice() else {
            return None;
        };
        let mut segs = Vec::new();
        for step in edges {
            let wall = shell.shape(step.beside?).upright(self.pull, level, tol)?;
            let point = |p: Option<&Vec3>| p.map(|p| on.to_local(*p));
            let (a, b) = (point(step.points.first())?, point(step.points.last())?);
            segs.push(match wall {
                Shape::Plane { .. } => Seg2::Line { a, b },
                Shape::Cylinder { origin, radius, .. } => {
                    let center = on.to_local(origin);
                    let turn = |p: Vec2| (p.y - center.y).det_atan2(p.x - center.x);
                    let middle = point(step.points.get(step.points.len() / 2))?;
                    let (start, by) = (turn(a), |p| (turn(p) - turn(a)).rem_euclid(TAU));
                    let sweep = if by(middle) < by(b) {
                        by(b)
                    } else {
                        by(b) - TAU
                    };
                    Seg2::Arc {
                        center,
                        radius,
                        start,
                        sweep,
                    }
                }
                _ => return None,
            });
        }
        // Seen from where the walls lean to, it runs to the left.
        let corners: Vec<Vec2> = edges
            .iter()
            .flat_map(|s| s.points.iter().map(|p| on.to_local(*p)))
            .collect();
        let after = corners.iter().cycle().skip(1);
        if corners
            .iter()
            .zip(after)
            .map(|(a, b)| a.cross(*b))
            .sum::<f64>()
            < 0.0
        {
            segs = segs.iter().rev().map(Seg2Geom::reversed).collect();
        }
        Some((
            on,
            Region2 {
                outer: Loop2 { segs },
                holes: Vec::new(),
            },
        ))
    }

    /// For each face of `straight`, the part with its walls upright from the end `end`, those of
    /// `shell` it was; `None` where one is left over.
    #[must_use]
    pub fn came_from(
        &self,
        shell: &Shell,
        end: usize,
        straight: &Shell,
        tol: &Tolerance,
    ) -> Option<Vec<Vec<usize>>> {
        let level = *self.at.get(end)?;
        let then = |f: usize| {
            let shape = shell.shape(f);
            if self.faces.contains(&f) {
                shape.upright(self.pull, level, tol)
            } else {
                Some(shape)
            }
        };
        let mut out = vec![Vec::new(); straight.faces.len()];
        for f in 0..shell.faces.len() {
            let now = then(f)?;
            let g = (0..straight.faces.len()).find(|&g| straight.shape(g).same_as(&now, tol))?;
            out.get_mut(g)?.push(f);
        }
        out.iter().all(|of| !of.is_empty()).then_some(out)
    }

    /// The end at which the sizes were meant, 0 or 1: where more of them are round values within
    /// `near`, else where the walls are widest apart, as a part narrows from where its mould opens.
    /// Only one with a flat face is an end.
    #[must_use]
    pub fn meant(&self, shell: &Shell, near: f64, tol: &Tolerance) -> Option<usize> {
        let known = |end: usize| self.ends.get(end).copied().flatten().is_some();
        // Of values known to a few hundredths every other one is near a round one.
        let per = if near <= 1e-3 { 100.0 } else { 2.0 };
        let round = |end: usize| {
            let level = self.at.get(end).copied().unwrap_or(0.0);
            let is = |v: &&f64| ((**v * per).round() / per - **v).abs() <= near;
            self.sizes(shell, level, tol).iter().filter(is).count()
        };
        let wide = usize::from(self.hollow);
        match (known(0), known(1)) {
            (true, true) => match round(0).cmp(&round(1)) {
                std::cmp::Ordering::Greater => Some(0),
                std::cmp::Ordering::Less => Some(1),
                std::cmp::Ordering::Equal => Some(wide),
            },
            (true, false) => Some(0),
            (false, true) => Some(1),
            (false, false) => None,
        }
    }

    /// How far apart its walls are at `level`, and how wide its rounds.
    fn sizes(&self, shell: &Shell, level: f64, tol: &Tolerance) -> Vec<f64> {
        let mut out = Vec::new();
        for (i, &f) in self.faces.iter().enumerate() {
            let shape = shell.shape(f);
            if let Some(r) = shape.radius_at(self.pull, level, tol) {
                out.push(r);
                continue;
            }
            let Some(way) = shape
                .normal_at(Vec3::ZERO)
                .and_then(|n| radial(n, self.pull))
            else {
                continue;
            };
            for &g in self.faces.iter().skip(i + 1) {
                let places = [f, g].map(|f| shell.shape(f).place_at(way, self.pull, level, tol));
                if let [Some(a), Some(b)] = places
                    && (a - b).abs() > tol.length
                {
                    out.push((a - b).abs());
                }
            }
        }
        out
    }
}

/// The walls that lean by one angle between the same two heights, those of a cavity first, then
/// those that cover less: what was made last is in what was made first.
#[must_use]
pub fn leaning(shell: &Shell, tol: &Tolerance) -> Vec<Leaning> {
    let mut ways: Vec<Vec3> = Vec::new();
    for f in &shell.faces {
        if let Shape::Plane { normal, .. } = f.shape
            && !ways.iter().any(|w| w.cross(normal).len() <= slack(tol))
        {
            ways.push(normal);
        }
    }
    let area = |l: &Leaning| -> f64 {
        let all = l.faces.iter().filter_map(|&f| shell.faces.get(f));
        all.map(|f| f.area).sum()
    };
    // Walls that lean against one direction lean against each other's too, if by less: meant is the
    // one that most of them lean against, and that the other faces are square to or run along.
    let plain = |way: Vec3| -> f64 {
        let straight = |f: &&crate::turned::Face| match f.shape {
            Shape::Plane { normal, .. } => {
                normal.cross(way).len() <= slack(tol) || normal.dot(way).abs() <= slack(tol)
            }
            _ => false,
        };
        shell.faces.iter().filter(straight).map(|f| f.area).sum()
    };
    let mut out: Vec<(f64, Leaning)> = Vec::new();
    for way in ways {
        let rest = plain(way);
        let both = [way, way * -1.0].into_iter();
        out.extend(
            both.flat_map(|pull| towards(shell, pull, tol))
                .map(|l| (rest, l)),
        );
    }
    out.sort_by(|(p, a), (q, b)| {
        (b.faces.len().cmp(&a.faces.len()))
            .then(q.total_cmp(p))
            .then(a.faces.cmp(&b.faces))
    });
    // Neither do walls known to lean end others.
    let mut kept: Vec<Leaning> = Vec::new();
    for (_, l) in out {
        let apart = |k: &Leaning| {
            let of = |a: &Leaning, b: &Leaning| {
                let ends = a.ends.iter().flatten();
                ends.chain(&a.faces).any(|f| b.faces.contains(f))
            };
            !of(&l, k) && !of(k, &l)
        };
        if kept.iter().all(apart) {
            kept.push(l);
        }
    }
    kept.sort_by(|a, b| {
        (b.hollow.cmp(&a.hollow))
            .then(area(a).total_cmp(&area(b)))
            .then(a.faces.cmp(&b.faces))
    });
    kept
}

/// The walls that lean along `pull`, by their angles and the heights they run between.
fn towards(shell: &Shell, pull: Vec3, tol: &Tolerance) -> Vec<Leaning> {
    let near = 2.0 * tol.length;
    let square = |f: usize, level: f64| {
        matches!(shell.shape(f), Shape::Plane { normal, point }
            if normal.cross(pull).len() <= slack(tol) && (point.dot(pull) - level).abs() <= near)
    };
    let mut out: Vec<Leaning> = Vec::new();
    let mut seen = vec![false; shell.faces.len()];
    for f in 0..shell.faces.len() {
        if seen.get(f).copied().unwrap_or(true) {
            continue;
        }
        let Some(lean) = shell.shape(f).lean(pull, tol) else {
            continue;
        };
        if lean <= slack(tol) || lean > FRAC_PI_6.det_sin() + slack(tol) {
            continue;
        }
        // One wall can be in several pieces.
        let wall = shell.patch(f, tol);
        for &g in &wall {
            if let Some(s) = seen.get_mut(g) {
                *s = true;
            }
        }
        let Some(at) = shell.reach(&wall, pull) else {
            continue;
        };
        let angle = lean.det_asin();
        let beside = shell.beside(&wall);
        let end = |level: f64| beside.iter().copied().find(|&n| square(n, level));
        let ends = [end(at[0]), end(at[1])];
        let same = |l: &&mut Leaning| {
            (l.angle - angle).abs() <= (10.0 * tol.angle).max(1e-7)
                && (l.at[0] - at[0]).abs() <= near
                && (l.at[1] - at[1]).abs() <= near
        };
        match out.iter_mut().find(same) {
            Some(l) => {
                l.faces.extend(&wall);
                for (own, new) in l.ends.iter_mut().zip(ends) {
                    *own = own.or(new);
                }
            }
            None => out.push(Leaning {
                pull,
                angle,
                ends,
                at,
                hollow: false,
                faces: wall,
            }),
        }
    }
    out.retain(|l| l.ends.iter().any(Option::is_some));
    for l in &mut out {
        l.faces.sort_unstable();
        l.hollow = facing_in(shell, &l.faces, l.pull);
    }
    out
}

/// Whether `walls` are the sides of a cavity: most of them face what is between them.
fn facing_in(shell: &Shell, walls: &[usize], pull: Vec3) -> bool {
    let mean = |points: &[Vec3]| {
        let all = points.iter().fold(Vec3::ZERO, |a, b| a + *b);
        all * (1.0 / points.len().max(1) as f64)
    };
    let middle = mean(&shell.rim(walls));
    let toward = |&w: &usize| match shell.shape(w) {
        Shape::Cone { outward, .. } => Some(if outward { -1.0 } else { 1.0 }),
        shape => {
            let p = mean(&shell.rim(&[w]));
            Some(
                (middle - p)
                    .dot(radial(shape.normal_at(p)?, pull)?)
                    .signum(),
            )
        }
    };
    let weighed = |w: &usize| Some(toward(w)? * shell.faces.get(*w)?.area);
    walls.iter().filter_map(weighed).sum::<f64>() > 0.0
}

#[cfg(test)]
#[path = "leaning_tests.rs"]
mod tests;
