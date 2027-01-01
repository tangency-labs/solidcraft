//! Cubes over a body's box, halved where more has to be known of the room in them.
//!
//! The room at a point is its distance from the body, less than 0 inside the material. Between two
//! points it changes by no more than their distance, so the room at a cube's middle bounds the room
//! all over the cube: no more than that and the half diagonal, no less than that less it.

use super::{Room, OP};
use crate::math::{Point3, Vec3};
use crate::{Result, SolidError};

/// How deep a cube may be halved. Its place is counted in cubes of this depth.
pub(super) const DEEPEST: u8 = 30;
/// The share of a ball's radius within which a point is sure to lie in it.
const SURE: f64 = 0.999;
/// Points asked for in one call: often enough to stop, few enough calls to make each cheap.
const BATCH: usize = 8192;

/// The six ways to a cube's neighbours: along which axis, and up or down.
const SIDES: [(usize, bool); 6] = [
    (0, false),
    (0, true),
    (1, false),
    (1, true),
    (2, false),
    (2, true),
];

/// What is known of the room at a cube's middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Known {
    /// The room, less than 0 in the material.
    Room(f64),
    /// So far from the body, on one side of it or the other.
    Apart(f64),
    /// Nothing.
    Nothing,
    /// The cube is outside the body's box.
    Outside,
}

impl Known {
    /// What this, known of `p`, comes to beside a point off the material and the room there: one of
    /// the two balls that the body leaves free holds the other's middle, so both are on one side.
    pub(super) fn beside(self, p: Point3, (q, room): (Point3, f64)) -> Known {
        match self {
            Known::Apart(r) if room > 0.0 && p.distance(q) < SURE * r.max(room) => Known::Room(r),
            known => known,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Cube {
    level: u8,
    at: [u32; 3],
    /// The first of its eight parts; 0 for a cube that is whole.
    parts: u32,
    pub(super) known: Known,
}

/// The cubes over a body's box.
pub(super) struct Tree {
    low: Point3,
    side: f64,
    /// The box the cubes are for: outside it nothing is asked.
    pub(super) bounds: [Point3; 2],
    cubes: Vec<Cube>,
    /// How many points may still be asked for.
    pub(super) left: usize,
}

/// Coordinate `axis` of `p`.
pub(super) fn part(p: Vec3, axis: usize) -> f64 {
    match axis {
        0 => p.x,
        1 => p.y,
        _ => p.z,
    }
}

/// The room at each of `points`: nothing, once more than `left` have been asked for.
pub(super) fn ask(room: &mut dyn Room, points: &[Point3], left: &mut usize) -> Result<Vec<Known>> {
    let Some(rest) = left.checked_sub(points.len()) else {
        *left = 0;
        return Ok(vec![Known::Nothing; points.len()]);
    };
    *left = rest;
    let mut out = Vec::new();
    for some in points.chunks(BATCH) {
        out.extend(room.at(some)?);
    }
    Ok(out)
}

impl Tree {
    /// One cube over the box from `low` to `high`, for `left` points.
    pub(super) fn new(room: &mut dyn Room, low: Point3, high: Point3, left: usize) -> Result<Self> {
        let size = high - low;
        let side = size.x.max(size.y).max(size.z);
        if !(side.is_finite() && side > 0.0) {
            return Err(SolidError::invalid_input(OP, "a body without a size"));
        }
        let mut tree = Self {
            low,
            side,
            bounds: [low, high],
            cubes: Vec::new(),
            left,
        };
        tree.cubes.push(Cube {
            level: 0,
            at: [0; 3],
            parts: 0,
            known: Known::Nothing,
        });
        let middle = tree.middle(0);
        let known = ask(room, &[middle], &mut tree.left)?;
        if let (Some(cube), Some(known)) = (tree.cubes.first_mut(), known.first()) {
            cube.known = *known;
        }
        Ok(tree)
    }

    pub(super) fn cube(&self, i: usize) -> Cube {
        let none = Cube {
            level: 0,
            at: [0; 3],
            parts: 0,
            known: Known::Nothing,
        };
        self.cubes.get(i).copied().unwrap_or(none)
    }

    pub(super) fn len(&self) -> usize {
        self.cubes.len()
    }

    /// The cubes that are not halved.
    pub(super) fn whole(&self) -> impl Iterator<Item = usize> + '_ {
        self.cubes
            .iter()
            .enumerate()
            .filter(|(_, c)| c.parts == 0)
            .map(|(i, _)| i)
    }

    fn width(&self, level: u8) -> f64 {
        self.side / f64::from(1_u32 << level.min(DEEPEST))
    }

    /// The length of cube `i`'s sides.
    pub(super) fn side(&self, i: usize) -> f64 {
        self.width(self.cube(i).level)
    }

    /// How far the furthest points of cube `i` are from its middle.
    pub(super) fn reach(&self, i: usize) -> f64 {
        self.side(i) * (crate::math::SQRT3 / 2.0)
    }

    pub(super) fn middle(&self, i: usize) -> Point3 {
        let c = self.cube(i);
        let w = self.width(c.level);
        let along = |at: u32| (f64::from(at) + 0.5) * w;
        let [x, y, z] = c.at;
        self.low + Vec3::new(along(x), along(y), along(z))
    }

    /// The room at the middle of cube `i`, as far as it is known to be there.
    pub(super) fn room(&self, i: usize) -> f64 {
        match self.cube(i).known {
            Known::Room(r) => r,
            Known::Apart(_) | Known::Nothing => f64::NEG_INFINITY,
            Known::Outside => f64::INFINITY,
        }
    }

    /// The most room anywhere in cube `i`.
    pub(super) fn most(&self, i: usize) -> f64 {
        match self.cube(i).known {
            Known::Room(r) | Known::Apart(r) => r + self.reach(i),
            Known::Nothing | Known::Outside => f64::INFINITY,
        }
    }

    pub(super) fn outside(&self, i: usize) -> bool {
        self.cube(i).known == Known::Outside
    }

    /// Whether `p` is outside the box, past its border.
    pub(super) fn past(&self, p: Point3) -> bool {
        let slack = self.side * 1e-9;
        let [low, high] = self.bounds;
        (0..3).any(|a| part(p, a) < part(low, a) - slack || part(p, a) > part(high, a) + slack)
    }

    /// Whether a point of cube `i` is on the box's border or outside it.
    pub(super) fn on_border(&self, i: usize) -> bool {
        let (m, half) = (self.middle(i), self.side(i) / 2.0);
        let slack = self.side * 1e-12;
        let [low, high] = self.bounds;
        (0..3).any(|a| {
            part(m, a) - half <= part(low, a) + slack || part(m, a) + half >= part(high, a) - slack
        })
    }

    /// The way straight out of the box from `p`, over its nearest side: where it leaves.
    pub(super) fn way_off(&self, p: Point3) -> Point3 {
        let [low, high] = self.bounds;
        let mut best = (f64::INFINITY, p);
        for axis in 0..3 {
            for (side, sign) in [(low, -1.0), (high, 1.0)] {
                let far = (part(side, axis) - part(p, axis)) * sign;
                if far < best.0 {
                    let mut to = Vec3::ZERO;
                    match axis {
                        0 => to.x = sign,
                        1 => to.y = sign,
                        _ => to.z = sign,
                    }
                    best = (far, p + to * far.max(0.0));
                }
            }
        }
        best.1
    }

    /// Halves the cubes `which`, those already halved or too small left out. How many were.
    pub(super) fn halve(&mut self, room: &mut dyn Room, which: &[usize]) -> Result<usize> {
        let first = self.cubes.len();
        let mut done = 0;
        for &i in which {
            let c = self.cube(i);
            if c.parts != 0 || c.level >= DEEPEST || c.known == Known::Outside {
                continue;
            }
            let Ok(parts) = u32::try_from(self.cubes.len()) else {
                break;
            };
            let Some(cube) = self.cubes.get_mut(i) else {
                continue;
            };
            cube.parts = parts;
            done += 1;
            let [x, y, z] = c.at.map(|a| a * 2);
            for p in 0..8_u32 {
                let at = [x + (p & 1), y + (p >> 1 & 1), z + (p >> 2 & 1)];
                self.cubes.push(Cube {
                    level: c.level + 1,
                    at,
                    parts: 0,
                    known: Known::Nothing,
                });
            }
        }
        let [low, high] = self.bounds;
        let mut asked = Vec::new();
        for i in first..self.cubes.len() {
            let (m, half) = (self.middle(i), self.side(i) / 2.0);
            let off = (0..3)
                .any(|a| part(m, a) - half >= part(high, a) || part(m, a) + half <= part(low, a));
            match self.cubes.get_mut(i) {
                Some(cube) if off => cube.known = Known::Outside,
                _ => asked.push((i, m)),
            }
        }
        let points: Vec<Point3> = asked.iter().map(|(_, p)| *p).collect();
        let known = ask(room, &points, &mut self.left)?;
        for ((i, _), known) in asked.into_iter().zip(known) {
            if let Some(cube) = self.cubes.get_mut(i) {
                cube.known = known;
            }
        }
        self.settle(first);
        Ok(done)
    }

    /// Tells the side of the whole cubes from number `first` on whose distance alone is known, and of
    /// their neighbours, by the cubes beside them: two middles of which one lies nearer to the other
    /// than any face does are on one side.
    pub(super) fn settle(&mut self, first: usize) {
        let apart = |t: &Self, i: usize| match t.cube(i).known {
            Known::Apart(r) if t.cube(i).parts == 0 => Some(r),
            _ => None,
        };
        let mut open: Vec<usize> = (first..self.cubes.len())
            .filter(|&i| apart(self, i).is_some())
            .collect();
        let mut near = Vec::new();
        while let Some(i) = open.pop() {
            let Some(r) = apart(self, i) else { continue };
            self.beside(i, &mut near);
            let side = near.iter().find_map(|&n| match self.cube(n).known {
                Known::Room(there) if there != 0.0 => {
                    let far = self.middle(i).distance(self.middle(n));
                    (far < SURE * r.max(there.abs())).then_some(there > 0.0)
                }
                _ => None,
            });
            if let (Some(off), Some(cube)) = (side, self.cubes.get_mut(i)) {
                cube.known = Known::Room(if off { r } else { -r });
                open.extend(near.iter().copied().filter(|&n| apart(self, n).is_some()));
            }
        }
    }

    /// Whether a ball of radius `least` may be about a middle in a cube of which no side is known.
    pub(super) fn untold(&self, least: f64) -> bool {
        let mut near = Vec::new();
        self.whole().any(|i| match self.cube(i).known {
            Known::Room(_) | Known::Outside => false,
            Known::Apart(_) => self.most(i) >= least,
            Known::Nothing => {
                self.beside(i, &mut near);
                let most = near.iter().filter_map(|&n| match self.cube(n).known {
                    Known::Room(r) | Known::Apart(r) => {
                        Some(r.abs() + self.middle(i).distance(self.middle(n)))
                    }
                    Known::Nothing | Known::Outside => None,
                });
                most.fold(f64::INFINITY, f64::min) + self.reach(i) >= least
            }
        })
    }

    /// The whole cube `p` is in.
    pub(super) fn holding(&self, p: Point3) -> usize {
        let deep = f64::from(1_u32 << DEEPEST);
        let place = |x: f64| ((x / self.side).clamp(0.0, 1.0) * deep).min(deep - 1.0) as u32;
        let d = p - self.low;
        self.down(DEEPEST, [place(d.x), place(d.y), place(d.z)])
    }

    /// The cube at `at` of `level`, or the larger whole one it is a part of.
    fn down(&self, level: u8, at: [u32; 3]) -> usize {
        let mut i = 0;
        for l in 1..=level {
            let c = self.cube(i);
            if c.parts == 0 {
                break;
            }
            let bit = |a: u32| (a >> (level - l)) & 1;
            let [x, y, z] = at;
            i = c.parts as usize + (bit(x) | bit(y) << 1 | bit(z) << 2) as usize;
        }
        i
    }

    /// The whole cubes that share a side, or a part of one, with whole cube `i`, into `out`.
    pub(super) fn beside(&self, i: usize, out: &mut Vec<usize>) {
        out.clear();
        let c = self.cube(i);
        let last = (1_u32 << c.level) - 1;
        for (axis, up) in SIDES {
            let mut at = c.at;
            let Some(a) = at.get_mut(axis) else { continue };
            if (up && *a == last) || (!up && *a == 0) {
                continue;
            }
            *a = if up { *a + 1 } else { *a - 1 };
            // Of a neighbour that is halved, the parts on the side of `i`.
            let mut open = vec![self.down(c.level, at)];
            while let Some(n) = open.pop() {
                match self.cube(n).parts {
                    0 => out.push(n),
                    parts => {
                        open.extend(
                            (0..8_usize)
                                .filter(|p| (p >> axis & 1 == 1) != up)
                                .map(|p| parts as usize + p),
                        );
                    }
                }
            }
        }
    }
}
