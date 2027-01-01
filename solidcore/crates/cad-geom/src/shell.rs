//! A part's faces with the edges between them: which side of an edge the material is on, which
//! faces two parts share, and what a dimension measures between them.
//!
//! Faces are told apart by the surface they lie on and by where their edges run, never by totals:
//! a bore moved by a millimetre has the same volume, area and count, and another place.

use std::f64::consts::{PI, TAU};

use cad_values::{Vec2, Vec3};

use crate::det::DetMath;
use crate::prism::Step;
use crate::turned::{Face, Shape, Tolerance, Triangles, corner_points, reach};
use crate::vec_geom::{Vec2Geom, Vec3Geom, polyline_distance};

impl Shape {
    /// The outward normal of the surface at its point `p`; `None` on an axis or apex.
    #[must_use]
    pub fn normal_at(&self, p: Vec3) -> Option<Vec3> {
        let (away, outward) = match *self {
            Shape::Plane { normal, .. } => return Some(normal),
            Shape::Cylinder {
                origin,
                axis,
                outward,
                ..
            } => (radial(p - origin, axis)?, outward),
            Shape::Cone {
                apex,
                axis,
                half_angle,
                outward,
            } => {
                let out = radial(p - apex, axis)?;
                (
                    out * half_angle.det_cos() - axis * half_angle.det_sin(),
                    outward,
                )
            }
            Shape::Sphere {
                centre, outward, ..
            } => ((p - centre).normalized()?, outward),
            Shape::Torus {
                centre,
                axis,
                major,
                outward,
                ..
            } => {
                let ring = centre + radial(p - centre, axis)? * major;
                ((p - ring).normalized()?, outward)
            }
            Shape::Other => return None,
        };
        Some(if outward { away } else { away * -1.0 })
    }

    /// It with the side its material is on, from the part's outward `normal` at its point `at`.
    #[must_use]
    pub fn facing(mut self, at: Vec3, normal: Vec3) -> Shape {
        if self.normal_at(at).is_none_or(|n| n.dot(normal) >= 0.0) {
            return self;
        }
        match &mut self {
            Shape::Plane { normal: own, .. } => *own = *own * -1.0,
            Shape::Cylinder { outward, .. }
            | Shape::Cone { outward, .. }
            | Shape::Sphere { outward, .. }
            | Shape::Torus { outward, .. } => *outward = !*outward,
            Shape::Other => {}
        }
        self
    }

    /// The line it turns about.
    #[must_use]
    pub fn axis(&self) -> Option<(Vec3, Vec3)> {
        match *self {
            Shape::Cylinder { origin, axis, .. } => Some((origin, axis)),
            Shape::Cone { apex, axis, .. } => Some((apex, axis)),
            Shape::Torus { centre, axis, .. } => Some((centre, axis)),
            _ => None,
        }
    }

    /// Whether both are one surface with the material on the same side.
    #[must_use]
    pub fn same_as(&self, o: &Shape, tol: &Tolerance) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() <= tol.length;
        let along = |a: Vec3, b: Vec3| a.cross(b).len() <= tol.angle;
        let on_line = |p: Vec3, q: Vec3, d: Vec3| (p - q).cross(d).len() <= tol.length;
        match (*self, *o) {
            (
                Shape::Plane { point, normal },
                Shape::Plane {
                    point: q,
                    normal: m,
                },
            ) => along(normal, m) && normal.dot(m) > 0.0 && (point - q).dot(m).abs() <= tol.length,
            (
                Shape::Cylinder {
                    origin,
                    axis,
                    radius,
                    outward,
                },
                Shape::Cylinder {
                    origin: q,
                    axis: d,
                    radius: r,
                    outward: out,
                },
            ) => outward == out && along(axis, d) && on_line(origin, q, d) && near(radius, r),
            (
                Shape::Cone {
                    apex,
                    axis,
                    half_angle,
                    outward,
                },
                Shape::Cone {
                    apex: q,
                    axis: d,
                    half_angle: h,
                    outward: out,
                },
            ) => {
                outward == out
                    && along(axis, d)
                    && axis.dot(d) > 0.0
                    && apex.dist(q) <= tol.length / h.det_sin().max(0.05)
                    && (half_angle - h).abs() <= tol.angle.max(tol.length * 0.01)
            }
            (
                Shape::Sphere {
                    centre,
                    radius,
                    outward,
                },
                Shape::Sphere {
                    centre: q,
                    radius: r,
                    outward: out,
                },
            ) => outward == out && centre.dist(q) <= tol.length && near(radius, r),
            (
                Shape::Torus {
                    centre,
                    axis,
                    major,
                    minor,
                    outward,
                },
                Shape::Torus {
                    centre: q,
                    axis: d,
                    major: a,
                    minor: b,
                    outward: out,
                },
            ) => {
                outward == out
                    && along(axis, d)
                    && centre.dist(q) <= tol.length
                    && near(major, a)
                    && near(minor, b)
            }
            _ => false,
        }
    }

    /// How far `p` is from the surface; `None` where it is not known.
    #[must_use]
    pub fn off(&self, p: Vec3) -> Option<f64> {
        let across = |q: Vec3, d: Vec3| {
            let v = p - q;
            (v - d * v.dot(d)).len()
        };
        Some(match *self {
            Shape::Plane { point, normal } => (p - point).dot(normal).abs(),
            Shape::Cylinder {
                origin,
                axis,
                radius,
                ..
            } => (across(origin, axis) - radius).abs(),
            Shape::Cone {
                apex,
                axis,
                half_angle,
                ..
            } => {
                let along = (p - apex).dot(axis);
                (across(apex, axis) * half_angle.det_cos() - along * half_angle.det_sin()).abs()
            }
            Shape::Sphere { centre, radius, .. } => (p.dist(centre) - radius).abs(),
            Shape::Torus {
                centre,
                axis,
                major,
                minor,
                ..
            } => {
                let ring = Vec2::new(across(centre, axis) - major, (p - centre).dot(axis));
                (ring.len() - minor).abs()
            }
            Shape::Other => return None,
        })
    }
}

/// The direction from the axis to `v`, of length 1.
pub(crate) fn radial(v: Vec3, axis: Vec3) -> Option<Vec3> {
    (v - axis * v.dot(axis)).normalized()
}

/// A part's faces, and each one's edges loop by loop.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shell {
    /// Its faces.
    pub faces: Vec<Face>,
    /// Each face's loops of edges.
    pub loops: Vec<Vec<Vec<Step>>>,
}

/// Where a face is along a direction: a plane square to it, or the axis of a round face, `out`
/// past it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// A face.
    Face {
        /// The face, by index.
        face: usize,
        /// Added to its place, as a radius for the far side of a round one.
        out: f64,
    },
    /// Halfway between two faces.
    Midway([usize; 2]),
    /// A place that stays.
    Fixed(f64),
}

/// What a dimension measures on a part.
#[derive(Clone, Debug, PartialEq)]
pub enum Gauge {
    /// A round face's diameter.
    Diameter(usize),
    /// A round face's radius, or a torus's tube's.
    Radius(usize),
    /// How far the second place is past the first, along a direction of length 1.
    Between {
        /// From here.
        from: Place,
        /// To here.
        to: Place,
        /// The direction.
        along: Vec3,
    },
    /// How far a bevel is set back on `on` from where that face would meet `other`.
    Setback {
        /// The bevel.
        bevel: usize,
        /// The face it is measured on.
        on: usize,
        /// The other face beside it.
        other: usize,
    },
    /// How far a wall leans from square to a flat face, in degrees.
    Lean {
        /// The wall.
        face: usize,
        /// The flat face.
        on: usize,
    },
    /// Another with walls that lean, each taken as upright from where it crosses a flat face.
    Upright {
        /// What is measured.
        of: Box<Gauge>,
        /// Each wall with the flat face it crosses.
        at: Vec<[usize; 2]>,
    },
}

impl Gauge {
    /// The faces it is measured on.
    #[must_use]
    pub fn faces(&self) -> Vec<usize> {
        let of = |p: &Place| match p {
            Place::Face { face, .. } => vec![*face],
            Place::Midway(faces) => faces.to_vec(),
            Place::Fixed(_) => Vec::new(),
        };
        match self {
            Gauge::Diameter(f) | Gauge::Radius(f) => vec![*f],
            Gauge::Between { from, to, .. } => of(from).into_iter().chain(of(to)).collect(),
            Gauge::Setback { bevel, .. } => vec![*bevel],
            Gauge::Lean { face, .. } => vec![*face],
            Gauge::Upright { of, .. } => of.faces(),
        }
    }

    /// It with every face numbered by `new`; `None` where one has no number there.
    #[must_use]
    pub fn renumbered(&self, new: &dyn Fn(usize) -> Option<usize>) -> Option<Gauge> {
        let place = |p: Place| {
            Some(match p {
                Place::Face { face, out } => Place::Face {
                    face: new(face)?,
                    out,
                },
                Place::Midway([a, b]) => Place::Midway([new(a)?, new(b)?]),
                fixed @ Place::Fixed(_) => fixed,
            })
        };
        Some(match *self {
            Gauge::Diameter(f) => Gauge::Diameter(new(f)?),
            Gauge::Radius(f) => Gauge::Radius(new(f)?),
            Gauge::Between { from, to, along } => Gauge::Between {
                from: place(from)?,
                to: place(to)?,
                along,
            },
            Gauge::Setback { bevel, on, other } => Gauge::Setback {
                bevel: new(bevel)?,
                on: new(on)?,
                other: new(other)?,
            },
            Gauge::Lean { face, on } => Gauge::Lean {
                face: new(face)?,
                on: new(on)?,
            },
            Gauge::Upright { ref of, ref at } => Gauge::Upright {
                of: Box::new(of.renumbered(new)?),
                at: at
                    .iter()
                    .map(|[wall, level]| Some([new(*wall)?, new(*level)?]))
                    .collect::<Option<_>>()?,
            },
        })
    }
}

/// How near a direction must be to square or along for an edge or face to count as it: looser than
/// [`Tolerance::angle`], as an edge's points lie in it only within a length.
pub(crate) fn slack(tol: &Tolerance) -> f64 {
    (10.0 * tol.angle).max(1e-5)
}

impl Shell {
    /// Whether no face is there.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    /// What face `f` is.
    #[must_use]
    pub fn shape(&self, f: usize) -> Shape {
        self.faces.get(f).map_or(Shape::Other, |f| f.shape)
    }

    /// Every edge of `f`.
    pub(crate) fn steps(&self, f: usize) -> impl Iterator<Item = &Step> {
        self.loops.get(f).into_iter().flatten().flatten()
    }

    /// `f` and the faces that go on from it on the same surface: a round one read from a file often
    /// is two halves.
    #[must_use]
    pub fn patch(&self, f: usize, tol: &Tolerance) -> Vec<usize> {
        let own = self.shape(f);
        let mut found = vec![f];
        let mut next = 0;
        while let Some(&g) = found.get(next) {
            next += 1;
            for n in self.steps(g).filter_map(|s| s.beside) {
                if !found.contains(&n) && self.shape(n).same_as(&own, tol) {
                    found.push(n);
                }
            }
        }
        found.sort_unstable();
        found
    }

    /// The edges of `patch` with a face outside it.
    pub(crate) fn border<'a>(
        &'a self,
        patch: &'a [usize],
    ) -> impl Iterator<Item = (&'a Step, usize)> + 'a {
        let out = |s: &'a Step| s.beside.filter(|n| !patch.contains(n)).map(|n| (s, n));
        patch.iter().flat_map(|&f| self.steps(f)).filter_map(out)
    }

    /// The faces beside `patch`, in order.
    #[must_use]
    pub fn beside(&self, patch: &[usize]) -> Vec<usize> {
        let mut out: Vec<usize> = self.border(patch).map(|(_, n)| n).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The points of the edges of `patch`.
    pub(crate) fn rim(&self, patch: &[usize]) -> Vec<Vec3> {
        let faces = patch.iter().filter_map(|&f| self.faces.get(f));
        faces.flat_map(|f| f.rim.iter().copied()).collect()
    }

    /// How far the edges of `patch` reach along `d`.
    pub(crate) fn reach(&self, patch: &[usize], d: Vec3) -> Option<[f64; 2]> {
        reach(self.rim(patch).into_iter().map(|p| p.dot(d)))
    }

    /// Whether the loops of the plane face `f` run clockwise seen from outside.
    fn reversed(&self, f: usize, normal: Vec3) -> bool {
        let area = |l: &Vec<Step>| {
            let points: Vec<Vec3> = l.iter().flat_map(|s| s.points.iter().copied()).collect();
            let first = points.first().copied().unwrap_or(Vec3::ZERO);
            let pairs = points.iter().zip(points.iter().skip(1));
            pairs
                .map(|(a, b)| (*a - first).cross(*b - first).dot(normal))
                .sum::<f64>()
        };
        let areas = self.loops.get(f).into_iter().flatten().map(area);
        areas.fold(
            0.0,
            |most: f64, a| if a.abs() > most.abs() { a } else { most },
        ) < 0.0
    }

    /// Whether the face beside the plane face `f` over `step` rises from it, on its outward side:
    /// the edge at the foot of a wall. False where it falls away, as at the part's outer edge;
    /// `None` where the two go on into each other.
    pub(crate) fn rises(&self, f: usize, step: &Step, tol: &Tolerance) -> Option<bool> {
        let Shape::Plane { normal, .. } = self.shape(f) else {
            return None;
        };
        // The stretch in the middle of the edge, as the loop runs with the face on its left.
        let k = step.points.len() / 2;
        let (a, b) = (step.points.get(k.checked_sub(1)?)?, step.points.get(k)?);
        let way = (*b - *a).normalized()?;
        let way = if self.reversed(f, normal) {
            way * -1.0
        } else {
            way
        };
        let beside = self.shape(step.beside?).normal_at(a.lerp(*b, 0.5))?;
        let up = way.cross(beside).dot(normal);
        (up.abs() > slack(tol)).then_some(up > 0.0)
    }

    /// A point of a flat or straight round face, as far from its edges as a few lines each way find
    /// one.
    #[must_use]
    pub fn inside(&self, f: usize) -> Option<Vec3> {
        const LINES: u32 = 9;
        let rim = self.rim(&[f]);
        let shares = || (1..=LINES).map(|k| f64::from(k) / f64::from(LINES + 1));
        let tried: Vec<Vec3> = match self.shape(f) {
            Shape::Plane { point, normal } => {
                let x = normal.any_perp();
                let y = normal.cross(x);
                let [a, b] = reach(rim.iter().map(|p| p.dot(x)))?;
                let [c, d] = reach(rim.iter().map(|p| p.dot(y)))?;
                let foot = normal * point.dot(normal);
                shares()
                    .flat_map(|u| shares().map(move |v| (u, v)))
                    .map(|(u, v)| foot + x * (a + u * (b - a)) + y * (c + v * (d - c)))
                    .collect()
            }
            Shape::Cylinder { axis, .. } => {
                let [a, b] = reach(rim.iter().map(|p| p.dot(axis)))?;
                let step = (rim.len() / 48).max(1);
                let on = rim.iter().step_by(step);
                on.flat_map(|p| shares().map(move |u| *p + axis * (a + u * (b - a) - p.dot(axis))))
                    .collect()
            }
            _ => return None,
        };
        let room = |p: &Vec3| {
            let lines = self.steps(f).map(|s| polyline_distance(*p, &s.points));
            lines.fold(f64::INFINITY, f64::min)
        };
        let held = tried.into_iter().filter(|p| self.holds(f, *p, 1e-6));
        // The first of those as far in as any, whatever the last bits say.
        held.map(|p| (room(&p), p))
            .reduce(|a, b| if b.0 > a.0 * (1.0 + 1e-9) { b } else { a })
            .map(|(_, p)| p)
    }

    /// Whether `p`, on the surface of face `f`, lies within its edges or no further than `near` out.
    #[must_use]
    pub fn holds(&self, f: usize, p: Vec3, near: f64) -> bool {
        let Some(face) = self.faces.get(f) else {
            return false;
        };
        let lines = || self.steps(f).map(|s| s.points.as_slice());
        let on_edge = || lines().any(|l| polyline_distance(p, l) <= near);
        match face.shape {
            Shape::Plane { point, normal } => {
                if (p - point).dot(normal).abs() > near {
                    return false;
                }
                let x = normal.any_perp();
                let y = normal.cross(x);
                let flat = |q: Vec3| Vec2::new((q - p).dot(x), (q - p).dot(y));
                // Round each loop as a whole: where two edges meet, their points differ by rounding,
                // and a point just as high as that corner would slip through between them.
                let round = |l: &Vec<Step>| -> Vec<Vec2> {
                    let points = l.iter().flat_map(|s| s.points.iter());
                    points.map(|q| flat(*q)).collect()
                };
                let loops: Vec<Vec<Vec2>> =
                    self.loops.get(f).into_iter().flatten().map(round).collect();
                let crossings = loops
                    .iter()
                    .flat_map(|l| l.iter().zip(l.iter().cycle().skip(1)))
                    .filter(|(a, b)| (a.y > 0.0) != (b.y > 0.0))
                    .filter(|(a, b)| a.x - a.y * (b.x - a.x) / (b.y - a.y) > 0.0);
                crossings.count() % 2 == 1 || on_edge()
            }
            Shape::Other => on_edge(),
            shape => {
                if shape.off(p).is_none_or(|o| o > near) {
                    return false;
                }
                let Some((origin, axis)) = shape.axis() else {
                    return on_edge() || self.left_of_edges(f, p);
                };
                let within = |[lo, hi]: [f64; 2]| {
                    let at = (p - origin).dot(axis);
                    let bulge = if let Shape::Torus { minor, .. } = shape {
                        minor
                    } else {
                        0.0
                    };
                    let apex = matches!(shape, Shape::Cone { .. }) && at <= hi && at >= -near;
                    apex || (at >= lo - near - bulge && at <= hi + near + bulge)
                };
                let along = reach(face.rim.iter().map(|q| (*q - origin).dot(axis)));
                along.is_some_and(within) && turns_past(&face.rim, origin, axis, p, near)
            }
        }
    }

    /// Whether a point of a sphere is on the side of every edge loop of `f` that the face is on:
    /// its loops run with it on their left, seen from outside the part.
    fn left_of_edges(&self, f: usize, p: Vec3) -> bool {
        let Shape::Sphere { centre, radius, .. } = self.shape(f) else {
            return false;
        };
        let Some(out) = self.shape(f).normal_at(p) else {
            return false;
        };
        let from = (p - centre) * (1.0 / radius);
        let x = out.any_perp();
        let y = out.cross(x);
        // Drawn from the point across, `p` in the middle: circles stay circles and sides sides.
        let flat = |q: &Vec3| {
            let d = (*q - centre) * (1.0 / radius);
            Vec2::new(d.dot(x), d.dot(y)) * (1.0 / (1.0 + d.dot(from)).max(1e-12))
        };
        self.loops.get(f).into_iter().flatten().all(|l| {
            let drawn: Vec<Vec2> = l.iter().flat_map(|s| s.points.iter().map(flat)).collect();
            let next = || drawn.iter().cycle().skip(1);
            let turn = |(a, b): (&Vec2, &Vec2)| a.cross(*b).det_atan2(a.dot(*b));
            let round: f64 = drawn.iter().zip(next()).map(turn).sum();
            let area: f64 = drawn.iter().zip(next()).map(|(a, b)| a.cross(*b)).sum();
            // Round `p` once to the left; or not round it, and then to the right about the rest.
            if round.abs() > PI {
                round > 0.0
            } else {
                area <= 1e-9
            }
        })
    }

    /// The face here that face `f` of `of` lies in: on the same surface, and round all of it.
    #[must_use]
    pub fn holder(&self, of: &Shell, f: usize, tol: &Tolerance) -> Option<usize> {
        match self.holders(of, f, tol).as_slice() {
            [g] => Some(*g),
            _ => None,
        }
    }

    /// The face here that face `f` of `of` lies in, or those that go on into each other on its
    /// surface and have it together.
    fn holders(&self, of: &Shell, f: usize, tol: &Tolerance) -> Vec<usize> {
        let Some(face) = of.faces.get(f) else {
            return Vec::new();
        };
        let step = (face.rim.len() / 24).max(1);
        let points: Vec<Vec3> = face.rim.iter().step_by(step).copied().collect();
        let near = 4.0 * tol.length + 0.02;
        let share = |on: &[usize]| {
            let held = |p: &&Vec3| on.iter().any(|g| self.holds(*g, **p, near));
            points.iter().filter(held).count() as f64 / points.len().max(1) as f64
        };
        let same = |g: &usize| match face.shape {
            Shape::Other => {
                let other = self.faces.get(*g);
                other.is_some_and(|o| {
                    o.shape == Shape::Other
                        && (o.area - face.area).abs() <= 1e-3 * o.area.max(face.area)
                })
            }
            shape => self.shape(*g).same_as(&shape, tol),
        };
        let all: Vec<usize> = (0..self.faces.len()).filter(same).collect();
        let best = |of: Vec<Vec<usize>>| {
            let mut best: Option<(Vec<usize>, f64)> = None;
            for one in of {
                let on = share(&one);
                if on >= 0.9 && best.as_ref().is_none_or(|(_, most)| on > *most) {
                    best = Some((one, on));
                }
            }
            best.map(|(one, _)| one)
        };
        let whole = best(all.iter().map(|g| vec![*g]).collect());
        whole.unwrap_or_else(|| {
            let patch = |g: &usize| Some(self.patch(*g, tol)).filter(|p| p.len() > 1);
            let parts = best(all.iter().filter_map(patch).collect()).unwrap_or_default();
            parts.into_iter().filter(|g| share(&[*g]) > 0.0).collect()
        })
    }

    /// For each face here those of `faces` of `of` that lie in it, with the ones that lie in none.
    /// Where a surface goes on into a face that none of them reaches, that face has its neighbour's.
    #[must_use]
    pub fn holding(
        &self,
        of: &Shell,
        faces: &[usize],
        tol: &Tolerance,
    ) -> (Vec<Vec<usize>>, Vec<usize>) {
        let mut out = vec![Vec::new(); self.faces.len()];
        let mut lost = Vec::new();
        for &f in faces {
            let on = self.holders(of, f, tol);
            if on.is_empty() {
                lost.push(f);
            }
            for g in on {
                if let Some(own) = out.get_mut(g) {
                    own.push(f);
                }
            }
        }
        for g in 0..out.len() {
            if out.get(g).is_some_and(Vec::is_empty) {
                let patch = self.patch(g, tol);
                let known = patch
                    .iter()
                    .filter_map(|n| out.get(*n))
                    .find(|o| !o.is_empty());
                if let (Some(known), Some(own)) = (known.cloned(), out.get_mut(g)) {
                    *own = known;
                }
            }
        }
        (out, lost)
    }

    /// The faces of each without a counterpart in the other: on the same surface, of the same area
    /// and with the same edges. Faces that go on into each other on one surface count as one.
    #[must_use]
    pub fn unlike(&self, o: &Shell, tol: &Tolerance) -> [Vec<usize>; 2] {
        [self.missing(o, tol), o.missing(self, tol)]
    }

    fn missing(&self, o: &Shell, tol: &Tolerance) -> Vec<usize> {
        // Points along a round edge are up to 0.01 mm off its chords, on both sides.
        let near = 2.0 * tol.length + 0.02;
        let mut out = Vec::new();
        let mut done = vec![false; self.faces.len()];
        for f in 0..self.faces.len() {
            if done.get(f).copied().unwrap_or(true) {
                continue;
            }
            let shape = self.shape(f);
            let own = if shape == Shape::Other {
                vec![f]
            } else {
                self.on(&shape, tol)
            };
            for &g in &own {
                if let Some(d) = done.get_mut(g) {
                    *d = true;
                }
            }
            let theirs = if shape == Shape::Other {
                self.like(f, o, near)
            } else {
                o.on(&shape, tol)
            };
            if theirs.is_empty() {
                out.extend(own);
                continue;
            }
            let lines = |s: &Shell, of: &[usize]| -> Vec<Vec<Vec3>> {
                s.border(of).map(|(e, _)| e.points.clone()).collect()
            };
            let (mine, other) = (lines(self, &own), lines(o, &theirs));
            let on = |p: &Vec3, lines: &[Vec<Vec3>]| {
                lines.iter().any(|l| polyline_distance(*p, l) <= near)
            };
            let long: f64 = mine
                .iter()
                .flat_map(|l| l.iter().zip(l.iter().skip(1)))
                .map(|(a, b)| a.dist(*b))
                .sum();
            let area = |s: &Shell, of: &[usize]| -> f64 {
                of.iter()
                    .filter_map(|&f| s.faces.get(f))
                    .map(|f| f.area)
                    .sum()
            };
            let (a, b) = (area(self, &own), area(o, &theirs));
            let same = (a - b).abs() <= 2.0 * tol.length * long + 1e-6 * a.max(b)
                && other.iter().flatten().all(|p| on(p, &mine))
                && mine.iter().flatten().all(|p| on(p, &other));
            if !same {
                // The ones to blame: those with an edge of their own, else all of them.
                let edge = |f: &usize| {
                    self.border(std::slice::from_ref(f))
                        .filter(|(_, n)| !own.contains(n))
                        .any(|(e, _)| !e.points.iter().all(|p| on(p, &other)))
                };
                let some: Vec<usize> = own.iter().copied().filter(edge).collect();
                out.extend(if some.is_empty() { own } else { some });
            }
        }
        out.sort_unstable();
        out
    }

    /// The faces on `shape`.
    fn on(&self, shape: &Shape, tol: &Tolerance) -> Vec<usize> {
        (0..self.faces.len())
            .filter(|f| self.shape(*f).same_as(shape, tol))
            .collect()
    }

    /// The faces of `o` on a surface with no name whose edges run along those of face `f`.
    fn like(&self, f: usize, o: &Shell, near: f64) -> Vec<usize> {
        let own: Vec<&[Vec3]> = self.steps(f).map(|s| s.points.as_slice()).collect();
        let on = |p: &Vec3| own.iter().any(|l| polyline_distance(*p, l) <= near);
        let like = |g: &usize| {
            o.shape(*g) == Shape::Other && o.faces.get(*g).is_some_and(|f| f.rim.iter().all(on))
        };
        (0..o.faces.len()).filter(like).collect()
    }

    /// What `gauge` measures here; `None` where a face is of another kind or stands otherwise.
    #[must_use]
    pub fn measure(&self, gauge: &Gauge, tol: &Tolerance) -> Option<f64> {
        self.measured(gauge, &|f| Some(self.shape(f)), tol)
    }

    /// What `gauge` measures with the faces as `shape` has them.
    fn measured(
        &self,
        gauge: &Gauge,
        shape: &dyn Fn(usize) -> Option<Shape>,
        tol: &Tolerance,
    ) -> Option<f64> {
        let radius = |f: usize| match shape(f)? {
            Shape::Cylinder { radius, .. } | Shape::Sphere { radius, .. } => Some(radius),
            Shape::Torus { minor, .. } => Some(minor),
            _ => None,
        };
        match *gauge {
            Gauge::Diameter(f) => radius(f).map(|r| 2.0 * r),
            Gauge::Radius(f) => radius(f),
            Gauge::Between { from, to, along } => {
                let face = |face: usize, out: f64| match shape(face)? {
                    Shape::Plane { point, normal } => {
                        (normal.cross(along).len() <= slack(tol)).then(|| point.dot(along))
                    }
                    Shape::Cylinder {
                        origin,
                        axis,
                        radius,
                        ..
                    } => (axis.dot(along).abs() <= slack(tol))
                        .then(|| origin.dot(along) + out * radius),
                    _ => None,
                };
                let at = |p: Place| match p {
                    Place::Fixed(at) => Some(at),
                    Place::Face { face: f, out } => face(f, out),
                    Place::Midway([a, b]) => Some(0.5 * (face(a, 0.0)? + face(b, 0.0)?)),
                };
                Some(at(to)? - at(from)?)
            }
            Gauge::Setback { bevel, on, other } => self.setback(bevel, on, other, tol),
            Gauge::Lean { face, on } => {
                let Shape::Plane { normal, .. } = shape(on)? else {
                    return None;
                };
                let lean = shape(face)?.lean(normal, tol)?;
                Some(lean.abs().min(1.0).det_asin().to_degrees())
            }
            Gauge::Upright { ref of, ref at } => {
                let upright = |f: usize| {
                    let Some([_, level]) = at.iter().find(|[wall, _]| *wall == f) else {
                        return shape(f);
                    };
                    match shape(*level)? {
                        Shape::Plane { point, normal } => {
                            shape(f)?.upright(normal, point.dot(normal), tol)
                        }
                        _ => None,
                    }
                };
                self.measured(of, &upright, tol)
            }
        }
    }

    /// How far face `bevel` is set back on `on` from where that would meet `other`.
    pub(crate) fn setback(
        &self,
        bevel: usize,
        on: usize,
        other: usize,
        tol: &Tolerance,
    ) -> Option<f64> {
        match (self.shape(bevel), self.shape(on), self.shape(other)) {
            (
                Shape::Plane {
                    point: c,
                    normal: n,
                },
                Shape::Plane {
                    point: p,
                    normal: a,
                },
                Shape::Plane {
                    point: q,
                    normal: b,
                },
            ) => {
                // In the plane of `on`, square to the edge: from the edge to the bevel.
                let edge = a.cross(b).normalized()?;
                let way = edge.cross(a);
                let sharp = meet([(a, p), (b, q), (edge, Vec3::ZERO)])?;
                let set = meet([(a, p), (n, c), (edge, Vec3::ZERO)])?;
                Some((set - sharp).dot(way).abs())
            }
            (Shape::Cone { .. }, on_shape, other_shape) => {
                let round = |s: Shape| match s {
                    Shape::Cylinder { radius, .. } => Some(radius),
                    _ => None,
                };
                let patch = self.patch(bevel, tol);
                let Shape::Cone { apex, axis, .. } = self.shape(bevel) else {
                    return None;
                };
                let rim = self.rim(&patch);
                let level = reach(rim.iter().map(|p| (*p - apex).dot(axis)))?;
                let wide = reach(rim.iter().map(|p| (*p - apex).cross(axis).len()))?;
                match (round(on_shape), round(other_shape)) {
                    // On the round face: along the axis. On the flat one: across it.
                    (Some(_), None) => Some(level[1] - level[0]),
                    (None, Some(_)) => Some(wide[1] - wide[0]),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The least and greatest corner of the box about it: where its edges are, and where its round
    /// faces reach furthest.
    #[must_use]
    pub fn bounds(&self) -> Option<[Vec3; 2]> {
        self.bounds_of(0..self.faces.len())
    }

    /// The same of some of its faces. Where a file splits their edges, and how finely they are
    /// drawn, makes no difference to it.
    #[must_use]
    pub fn bounds_of(&self, faces: impl IntoIterator<Item = usize>) -> Option<[Vec3; 2]> {
        let ways = [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ];
        let mut points: Vec<Vec3> = Vec::new();
        let own = faces
            .into_iter()
            .filter_map(|i| Some((i, self.faces.get(i)?)));
        for (i, face) in own {
            points.extend(face.rim.iter().copied());
            for e in ways.into_iter().flat_map(|w| [w, w * -1.0]) {
                let furthest = match face.shape {
                    Shape::Cylinder {
                        origin,
                        axis,
                        radius,
                        ..
                    } => radial(e, axis)
                        .map(|out| (origin + out * radius, axis))
                        .map_or_else(Vec::new, |(at, axis)| {
                            let along = reach(face.rim.iter().map(|q| (*q - origin).dot(axis)));
                            along.map_or_else(Vec::new, |h| h.map(|h| at + axis * h).to_vec())
                        }),
                    Shape::Cone {
                        apex,
                        axis,
                        half_angle,
                        ..
                    } => radial(e, axis).map_or_else(Vec::new, |out| {
                        let along = reach(face.rim.iter().map(|q| (*q - apex).dot(axis)));
                        let wide = half_angle.det_sin() / half_angle.det_cos();
                        let at = |h: f64| apex + axis * h + out * (h * wide);
                        along.map_or_else(Vec::new, |h| h.map(at).to_vec())
                    }),
                    Shape::Sphere { centre, radius, .. } => vec![centre + e * radius],
                    Shape::Torus {
                        centre,
                        axis,
                        major,
                        minor,
                        ..
                    } => radial(e, axis)
                        .map(|out| centre + out * major + e * minor)
                        .into_iter()
                        .collect(),
                    Shape::Plane { .. } | Shape::Other => Vec::new(),
                };
                points.extend(furthest.into_iter().filter(|p| self.holds(i, *p, 1e-6)));
            }
        }
        let corner = |least: bool| {
            let of = |c: fn(&Vec3) -> f64| {
                let [lo, hi] = reach(points.iter().map(c))?;
                Some(if least { lo } else { hi })
            };
            Some(Vec3::new(of(|p| p.x)?, of(|p| p.y)?, of(|p| p.z)?))
        };
        (!points.is_empty())
            .then(|| Some([corner(true)?, corner(false)?]))
            .flatten()
    }

    /// For each face the triangles of `mesh` that lie on it, by index, and how far their corners
    /// are from it: the root mean square and the most.
    #[must_use]
    pub fn regions(&self, mesh: &Triangles, tol: f64) -> Vec<Region> {
        let mut out: Vec<Region> = vec![Region::default(); self.faces.len()];
        let mut sums = vec![(0.0_f64, 0_usize); self.faces.len()];
        for (i, t) in mesh.sides.iter().enumerate() {
            let Some(at) = corner_points(&mesh.corners, *t) else {
                continue;
            };
            let mid = (at[0] + at[1] + at[2]) * (1.0 / 3.0);
            let flat = (at[1] - at[0]).cross(at[2] - at[0]).normalized();
            let mut best: Option<(usize, [f64; 3], f64)> = None;
            for f in 0..self.faces.len() {
                let shape = self.shape(f);
                let off = at.map(|p| shape.off(p).unwrap_or(f64::INFINITY));
                let most = off.into_iter().fold(0.0, f64::max);
                if most > tol {
                    continue;
                }
                // The middle of a facet is inside its round: the foot of it is what the face holds.
                let foot = match (shape.off(mid), shape.normal_at(mid)) {
                    (Some(o), Some(n)) => [mid + n * o, mid - n * o]
                        .into_iter()
                        .min_by(|a, b| {
                            let of = |p: Vec3| shape.off(p).unwrap_or(f64::INFINITY);
                            of(*a).total_cmp(&of(*b))
                        })
                        .unwrap_or(mid),
                    _ => mid,
                };
                let faces_it = match (flat, shape.normal_at(foot)) {
                    (Some(n), Some(m)) => n.dot(m) > 0.5,
                    _ => true,
                };
                if faces_it
                    && best.is_none_or(|(_, _, o)| most < o)
                    && self.holds(f, foot, 2.0 * tol)
                {
                    best = Some((f, off, most));
                }
            }
            if let Some((f, off, most)) = best
                && let (Some(r), Some((sum, n))) = (out.get_mut(f), sums.get_mut(f))
            {
                let shape = self.shape(f);
                let sides = [(at[0], at[1]), (at[1], at[2]), (at[2], at[0])];
                let sag = sides
                    .map(|(a, b)| shape.off(a.lerp(b, 0.5)).unwrap_or(0.0))
                    .into_iter()
                    .fold(0.0, f64::max);
                r.sag = r.sag.max(sag);
                r.triangles.push(i);
                r.most = r.most.max(most);
                *sum += off.iter().map(|o| o * o).sum::<f64>();
                *n += 3;
            }
        }
        for (r, (sum, n)) in out.iter_mut().zip(sums) {
            r.rms = (sum / n.max(1) as f64).sqrt();
        }
        out
    }
}

/// The triangles of a mesh on one face.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Region {
    /// The triangles, by index.
    pub(crate) triangles: Vec<usize>,
    /// How far their corners are from the face: the root mean square.
    pub rms: f64,
    /// The most.
    pub most: f64,
    /// How far the middles of the triangles' sides are from it at most: how coarse they are.
    pub sag: f64,
}

impl Region {
    /// How many triangles lie on it.
    #[must_use]
    pub fn count(&self) -> usize {
        self.triangles.len()
    }

    /// The angle the coarsest facet spans on a round of `radius`, by how far its middle is inside:
    /// a half turn at most, and none on a round of no size.
    #[must_use]
    pub fn widest(&self, radius: f64) -> f64 {
        if radius > 0.0 {
            2.0 * (1.0 - (self.sag / radius).clamp(0.0, 1.0)).det_acos()
        } else {
            0.0
        }
    }

    /// The triangles' numbers in runs of one after the other, each as its first and last.
    #[must_use]
    pub fn runs(&self) -> Vec<[usize; 2]> {
        let mut out: Vec<[usize; 2]> = Vec::new();
        for &i in &self.triangles {
            match out.last_mut() {
                Some([_, to]) if *to + 1 == i => *to = i,
                _ => out.push([i, i]),
            }
        }
        out
    }
}

/// The point where three planes meet, each by its normal and a point on it.
pub(crate) fn meet(planes: [(Vec3, Vec3); 3]) -> Option<Vec3> {
    let [(a, p), (b, q), (c, r)] = planes;
    let whole = a.dot(b.cross(c));
    let sum = b.cross(c) * a.dot(p) + c.cross(a) * b.dot(q) + a.cross(b) * c.dot(r);
    (whole.abs() > 1e-9).then(|| sum * (1.0 / whole))
}

/// The angles about an axis at which points lie, in order.
fn angles(points: &[Vec3], origin: Vec3, axis: Vec3) -> Vec<f64> {
    let x = axis.any_perp();
    let y = axis.cross(x);
    let mut at: Vec<f64> = points
        .iter()
        .map(|p| *p - origin)
        .map(|v| Vec2::new(v.dot(x), v.dot(y)))
        .filter(|v| v.len() > 1e-9)
        .map(|v| v.angle().rem_euclid(TAU))
        .collect();
    at.sort_by(f64::total_cmp);
    at
}

/// The widest angle about an axis without one of `points`, radians: from where, and how wide.
pub(crate) fn widest_gap(points: &[Vec3], origin: Vec3, axis: Vec3) -> (f64, f64) {
    let at = angles(points, origin, axis);
    let (Some(first), Some(last)) = (at.first(), at.last()) else {
        return (0.0, TAU);
    };
    let round = (*last, first + TAU - last);
    at.iter()
        .zip(at.iter().skip(1))
        .map(|(a, b)| (*a, b - a))
        .fold(round, |best, g| if g.1 > best.1 { g } else { best })
}

/// Whether `p` is about the axis where `rim` is, not in the part of the round it leaves out.
fn turns_past(rim: &[Vec3], origin: Vec3, axis: Vec3, p: Vec3, near: f64) -> bool {
    let (from, wide) = widest_gap(rim, origin, axis);
    if wide < TAU / 6.0 {
        return true;
    }
    let v = p - origin;
    let out = v - axis * v.dot(axis);
    let radius = out.len();
    let Some(at) = angles(&[p], origin, axis).first().copied() else {
        return true;
    };
    let into = (at - from).rem_euclid(TAU);
    let edge = near / radius.max(1e-9);
    into <= edge || into >= wide - edge
}

#[cfg(test)]
#[path = "shell_tests.rs"]
pub(crate) mod tests;
