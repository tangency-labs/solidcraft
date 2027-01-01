//! The outline of a foot with straight sides, a tab's rectangle or a nut's hexagon, standing on a flat face: its corners
//! in order, the ways its sides look, its middle and size, and places spread round that middle. SolidCraft's weld-on
//! parts lay the ring round such a foot with it, and the spots melted under one.
//!
//! Every function takes plain values and returns a value, or `None` on input that is no such outline; none panics.

use crate::det;
use crate::vector::{cross, dot, length, scaled, signed_unit_angle, unit};

type P3 = [f64; 3];

/// A corner that turns less than this (radians) is a point on a straight side.
const STRAIGHT: f64 = 1e-6;

/// A convex outline of straight sides in one plane.
#[derive(Clone, Debug, PartialEq)]
pub struct FootOutline {
    /// Its corners, counter-clockwise about the way up. The first is where the side it was read from starts. A rounded
    /// corner is where its two sides would meet.
    pub corners: Vec<P3>,
    /// The radius each of its corners is rounded with, 0 for a sharp one.
    pub rounds: Vec<f64>,
    /// The unit way up, square to its plane.
    pub up: P3,
    /// The middle of its area.
    pub middle: P3,
    /// The radius of the largest circle about its middle that stays within it.
    pub inner: f64,
    /// The radius of the circle about its middle that holds all of it.
    pub outer: f64,
    /// Its area.
    pub area: f64,
}

/// One side of a [`FootOutline`] and the corner it ends at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootSide {
    /// Where it starts and ends, short of a corner that is rounded.
    pub ends: [P3; 2],
    /// The unit way along it.
    pub along: P3,
    /// The unit way out of the outline.
    pub out: P3,
    /// Its length.
    pub length: f64,
    /// How far the outline turns at its end (radians, above 0 and below half a turn).
    pub turn: f64,
    /// What it turns about there: the middle of the arc that rounds the corner, or the sharp corner itself.
    pub about: P3,
    /// The arc that rounds that corner, by its start, its middle point and its end; `None` for a sharp one.
    pub arc: Option<[P3; 3]>,
}

fn plus(a: P3, b: P3) -> P3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn minus(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The unit way from `a` to `b` in the plane square to the unit `up`.
fn level(a: P3, b: P3, up: P3) -> Option<P3> {
    let way = minus(b, a);
    unit(minus(way, scaled(up, dot(way, up))))
}

impl FootOutline {
    /// The outline that side `first` of `sides` belongs to; the sides come in any order and run either way, and may hold
    /// other loops too. `up` is the way out of the face it stands on. Points within `tol` of each other are one.
    /// `None` where the sides do not close, do not lie in one plane, or turn inwards somewhere.
    #[must_use]
    pub fn of(sides: &[[P3; 2]], first: usize, up: P3, tol: f64) -> Option<Self> {
        Self::joined(sides, &[], first, up, tol)
    }

    /// [`Self::of`] for an outline whose corners may be rounded by `arcs`, each by its two ends and its middle; arcs of
    /// other loops may be among them. `None` too where an arc does not run on smoothly from the sides beside it, or two
    /// meet with no straight side between.
    #[must_use]
    pub fn rounded(
        sides: &[[P3; 2]],
        arcs: &[([P3; 2], P3)],
        first: usize,
        up: P3,
        tol: f64,
    ) -> Option<Self> {
        let mut drawn = sides.to_vec();
        let mut met = Vec::with_capacity(arcs.len());
        for (ends, about) in arcs {
            // the way from the arc's middle to that of its chord leads on to where the sides beside it meet
            let half = scaled(plus(minus(ends[0], *about), minus(ends[1], *about)), 0.5);
            let (radius, off) = (length(minus(ends[0], *about)), length(half));
            if off <= tol {
                continue;
            }
            let corner = plus(*about, scaled(half, radius * radius / (off * off)));
            // the side that ends at `end`, and which of its ends that is, if it runs straight on to the corner
            let beside = |end: P3| {
                let near = |p: P3| length(minus(p, end)) <= tol;
                let (side, at, other) =
                    drawn.iter().enumerate().find_map(|(i, &[from, to])| {
                        match (near(from), near(to)) {
                            (true, _) => Some((i, 0, to)),
                            (_, true) => Some((i, 1, from)),
                            _ => None,
                        }
                    })?;
                let (way, on) = (unit(minus(end, other))?, minus(corner, end));
                let ahead = dot(on, way);
                (ahead > 0.0 && length(minus(on, scaled(way, ahead))) <= tol).then_some((side, at))
            };
            // (an arc that rounds no corner is left out: the outline is then not closed, or it was another loop's)
            let (Some(one), Some(two)) = (beside(ends[0]), beside(ends[1])) else {
                continue;
            };
            for (side, at) in [one, two] {
                if let Some(end) = drawn.get_mut(side).and_then(|ends| ends.get_mut(at)) {
                    *end = corner;
                }
            }
            met.push((corner, radius));
        }
        Self::joined(&drawn, &met, first, up, tol)
    }

    /// The outline of `sides`, drawn on to their corners, with the corners `met` rounded by a radius each.
    fn joined(
        sides: &[[P3; 2]],
        met: &[(P3, f64)],
        first: usize,
        up: P3,
        tol: f64,
    ) -> Option<Self> {
        let up = unit(up)?;
        let near = |a: P3, b: P3| length(minus(a, b)) <= tol;
        let [start, mut at] = *sides.get(first)?;
        let mut left: Vec<[P3; 2]> = sides
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != first)
            .map(|(_, side)| *side)
            .collect();
        let mut corners = vec![start];
        while !near(at, start) {
            corners.push(at);
            let next = left
                .iter()
                .position(|[a, b]| near(*a, at) || near(*b, at))?;
            let [a, b] = left.swap_remove(next);
            at = if near(a, at) { b } else { a };
        }
        if corners
            .iter()
            .any(|p| dot(minus(*p, start), up).abs() > tol)
        {
            return None;
        }
        let twice = |a: P3, b: P3| dot(cross(minus(a, start), minus(b, start)), up);
        let area = corners
            .iter()
            .zip(corners.iter().skip(1))
            .map(|(a, b)| twice(*a, *b))
            .sum::<f64>();
        if area < 0.0
            && let Some((_, others)) = corners.split_first_mut()
        {
            others.reverse();
        }
        // a point on a straight side is no corner
        let count = corners.len();
        let mut turning = Vec::with_capacity(count);
        let befores = corners.iter().cycle().skip(count.saturating_sub(1));
        let afters = corners.iter().cycle().skip(1);
        for ((&p, &before), &after) in corners.iter().zip(befores).zip(afters) {
            if signed_unit_angle(up, level(before, p, up)?, level(p, after, up)?)?.abs() > STRAIGHT
            {
                turning.push(p);
            }
        }
        let corners = turning;
        let &[from, _, _, ..] = corners.as_slice() else {
            return None;
        };
        let (mut area, mut weighed) = (0.0, [0.0; 3]);
        for (a, b) in corners.iter().zip(corners.iter().skip(1)) {
            let (a, b) = (minus(*a, from), minus(*b, from));
            let part = dot(cross(a, b), up) / 2.0;
            area += part;
            weighed = plus(weighed, scaled(plus(a, b), part / 3.0));
        }
        if !(area.is_finite() && area > 0.0) {
            return None;
        }
        let rounds: Vec<f64> = corners
            .iter()
            .map(|p| {
                met.iter()
                    .find(|(at, _)| near(*at, *p))
                    .map_or(0.0, |(_, radius)| *radius)
            })
            .collect();
        let mut outline = Self {
            corners,
            rounds,
            up,
            middle: from,
            inner: 0.0,
            outer: 0.0,
            area,
        };
        let sides = outline.sides()?;
        for (i, side) in sides
            .iter()
            .enumerate()
            .filter(|(_, side)| side.arc.is_some())
        {
            // less what lies outside the arc: the kite from its middle to the corner, less its sector
            let (radius, half) = (outline.round(i + 1), side.turn / 2.0);
            let (kite, sector) = (radius * radius * det::tan(half), radius * radius * half);
            let to_kite = radius * (det::cos(half) + 1.0 / det::cos(half)) / 3.0;
            let to_sector = 2.0 * radius * det::sin(half) / (3.0 * half);
            let way = unit(minus(outline.corner(i + 1), side.about))?;
            let about = scaled(minus(side.about, from), kite - sector);
            weighed = minus(
                weighed,
                plus(about, scaled(way, kite * to_kite - sector * to_sector)),
            );
            area -= kite - sector;
        }
        let middle = plus(from, scaled(weighed, 1.0 / area));
        (outline.middle, outline.area) = (middle, area);
        outline.inner = sides
            .iter()
            .map(|side| dot(minus(side.ends[0], middle), side.out))
            .fold(f64::INFINITY, f64::min);
        let far = |(i, side): (usize, &FootSide)| {
            length(minus(side.about, middle)) + outline.round(i + 1)
        };
        outline.outer = sides.iter().enumerate().map(far).fold(0.0, f64::max);
        (outline.inner > 0.0).then_some(outline)
    }

    /// Corner `i`, counted on round the outline.
    fn corner(&self, i: usize) -> P3 {
        self.corners
            .get(i % self.corners.len())
            .copied()
            .unwrap_or(self.middle)
    }

    /// The radius corner `i` is rounded with, counted as [`Self::corner`] counts.
    fn round(&self, i: usize) -> f64 {
        self.rounds
            .get(i % self.corners.len())
            .copied()
            .unwrap_or(0.0)
    }

    /// Its sides in order, the first from its first corner. `None` where it turns inwards, or a rounding leaves nothing of
    /// a side.
    #[must_use]
    pub fn sides(&self) -> Option<Vec<FootSide>> {
        let count = self.corners.len();
        let ways: Vec<P3> = (0..count)
            .map(|i| level(self.corner(i), self.corner(i + 1), self.up))
            .collect::<Option<_>>()?;
        // how far the outline turns at each corner, and how much of the sides beside it the rounding takes
        let before = ways.iter().cycle().skip(count.saturating_sub(1));
        let turns: Vec<f64> = ways
            .iter()
            .zip(before)
            .map(|(way, before)| signed_unit_angle(self.up, *before, *way))
            .collect::<Option<_>>()?;
        if turns
            .iter()
            .any(|turn| !(*turn > STRAIGHT && *turn < core::f64::consts::PI - STRAIGHT))
        {
            return None;
        }
        let cuts: Vec<f64> = turns
            .iter()
            .enumerate()
            .map(|(i, turn)| self.round(i) * det::tan(turn / 2.0))
            .collect();
        // each side with what is at the corner it ends at: the way on from there, the turn and the cut
        let nexts = ways.iter().zip(&turns).zip(&cuts).cycle().skip(1);
        ways.iter()
            .zip(&cuts)
            .zip(nexts)
            .enumerate()
            .map(|(i, ((&along, &cut), ((&onward, &turn), &next_cut)))| {
                let (from, to, out) = (self.corner(i), self.corner(i + 1), cross(along, self.up));
                let left = length(minus(to, from)) - cut - next_cut;
                if left <= 0.0 {
                    return None;
                }
                let ends = [
                    plus(from, scaled(along, cut)),
                    minus(to, scaled(along, next_cut)),
                ];
                let radius = self.round(i + 1);
                let about = minus(ends[1], scaled(out, radius));
                let arc = if radius > 0.0 {
                    let way = unit(minus(to, about))?;
                    Some([
                        ends[1],
                        plus(about, scaled(way, radius)),
                        plus(to, scaled(onward, next_cut)),
                    ])
                } else {
                    None
                };
                Some(FootSide {
                    ends,
                    along,
                    out,
                    length: left,
                    turn,
                    about,
                    arc,
                })
            })
            .collect()
    }

    /// Where the outline is at each of its corners: the corner, or the middle point of the arc that rounds it. `None` as
    /// [`Self::sides`].
    #[must_use]
    pub fn tips(&self) -> Option<Vec<P3>> {
        Some(
            self.sides()?
                .iter()
                .map(|side| side.arc.map_or(side.about, |[_, tip, _]| tip))
                .collect(),
        )
    }
}

/// `count` places evenly on the circle of `radius` about `middle`, the first along the unit `x`, turning towards the
/// unit `y`.
#[must_use]
pub fn places_round(middle: P3, [x, y]: [P3; 2], radius: f64, count: u32) -> Vec<P3> {
    let place = |k: u32| {
        let (sin, cos) = det::sin_cos(core::f64::consts::TAU * f64::from(k) / f64::from(count));
        plus(
            middle,
            plus(scaled(x, radius * cos), scaled(y, radius * sin)),
        )
    };
    (0..count).map(place).collect()
}

/// How far apart neighbours of `count` places evenly on a circle of `diameter` are; infinite for one alone.
#[must_use]
pub fn apart_round(diameter: f64, count: u32) -> f64 {
    if count < 2 {
        f64::INFINITY
    } else {
        diameter * det::sin(core::f64::consts::PI / f64::from(count))
    }
}

/// A row of round spots, `across` wide on a circle of diameter `circle`, held off a hole of radius `hole` in its middle:
/// the circle and the width left, each spot keeping its outer side. `None` where nothing is left.
#[must_use]
pub fn clear_of_hole(circle: f64, across: f64, hole: f64) -> Option<[f64; 2]> {
    let (inner, outer) = ((circle - across) / 2.0, f64::midpoint(circle, across));
    if inner >= hole {
        return Some([circle, across]);
    }
    (outer > hole).then_some([outer + hole, outer - hole])
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    const UP: P3 = [0.0, 0.0, 1.0];

    fn near(a: P3, b: P3) -> bool {
        length(minus(a, b)) < 1e-9
    }

    /// A rectangle 10 x 4 at z 2 from (0, 0), its sides out of order, two turned round, with a second loop beside them and
    /// a point in the middle of its long side. Middle (5, 2, 2); to the nearest side 2, to a corner the root of 5² + 2² =
    /// 5.385164807; area 40. Read from the side that starts at (10, 4), which runs clockwise.
    #[test]
    fn a_rectangle_is_read_from_its_loose_sides_w909() {
        let p = |x: f64, y: f64| [x, y, 2.0];
        let sides = [
            [p(10.0, 4.0), p(10.0, 0.0)],
            [p(0.0, 0.0), p(5.0, 0.0)],
            [p(20.0, 0.0), p(21.0, 0.0)],
            [p(0.0, 4.0), p(0.0, 0.0)],
            [p(10.0, 0.0), p(5.0, 0.0)],
            [p(10.0, 4.0), p(0.0, 4.0)],
        ];
        let foot = FootOutline::of(&sides, 0, UP, 1e-6).unwrap();
        assert_eq!(
            foot.corners,
            [p(10.0, 4.0), p(0.0, 4.0), p(0.0, 0.0), p(10.0, 0.0)]
        );
        assert!(near(foot.middle, p(5.0, 2.0)), "{foot:?}");
        assert!(
            (foot.inner - 2.0).abs() < 1e-12
                && (foot.outer - 5.385_164_807).abs() < 1e-9
                && (foot.area - 40.0).abs() < 1e-12,
            "{foot:?}"
        );
        let round = foot.sides().unwrap();
        assert!(
            near(round[0].out, [0.0, 1.0, 0.0])
                && near(round[0].along, [-1.0, 0.0, 0.0])
                && (round[0].length - 10.0).abs() < 1e-12,
            "{round:?}"
        );
        assert!(
            round
                .iter()
                .all(|side| (side.turn - core::f64::consts::FRAC_PI_2).abs() < 1e-12),
            "{round:?}"
        );
        // from below it is the same outline, the other way round
        let below = FootOutline::of(&sides, 0, [0.0, 0.0, -1.0], 1e-6).unwrap();
        assert_eq!(
            below.corners,
            [p(10.0, 4.0), p(10.0, 0.0), p(0.0, 0.0), p(0.0, 4.0)]
        );
        // one side short, and an L, are none
        assert_eq!(FootOutline::of(&sides[..5], 0, UP, 1e-6), None);
        let l = [
            p(0.0, 0.0),
            p(4.0, 0.0),
            p(4.0, 1.0),
            p(1.0, 1.0),
            p(1.0, 4.0),
            p(0.0, 4.0),
        ];
        let l: Vec<[P3; 2]> = (0..6).map(|i| [l[i], l[(i + 1) % 6]]).collect();
        assert_eq!(FootOutline::of(&l, 0, UP, 1e-6), None);
    }

    /// The rectangle 10 x 4 with corners rounded by 1: each takes 1 - pi / 4 away, 36 + pi = 39.141592654 is left; the middle
    /// stays at (5, 2); the arcs' middles lie (4, 1) from it, so it reaches √17 + 1 = 5.123105626; its sides are 8 and 2
    /// long. A slot in its middle (another loop, two half turns) is left alone, and a corner cut by a scoop is refused.
    #[test]
    fn a_rectangle_with_rounded_corners_w909b() {
        let p = |x: f64, y: f64| [x, y, 0.0];
        let sides = [
            [p(1.0, 0.0), p(9.0, 0.0)],
            [p(10.0, 1.0), p(10.0, 3.0)],
            [p(1.0, 4.0), p(9.0, 4.0)],
            [p(0.0, 3.0), p(0.0, 1.0)],
            [p(4.0, 1.5), p(6.0, 1.5)],
            [p(4.0, 2.5), p(6.0, 2.5)],
        ];
        let arcs = [
            ([p(9.0, 0.0), p(10.0, 1.0)], p(9.0, 1.0)),
            ([p(9.0, 4.0), p(10.0, 3.0)], p(9.0, 3.0)),
            ([p(1.0, 4.0), p(0.0, 3.0)], p(1.0, 3.0)),
            ([p(0.0, 1.0), p(1.0, 0.0)], p(1.0, 1.0)),
            ([p(6.0, 1.5), p(6.0, 2.5)], p(6.0, 2.0)),
            ([p(4.0, 1.5), p(4.0, 2.5)], p(4.0, 2.0)),
        ];
        let foot = FootOutline::rounded(&sides, &arcs, 0, UP, 1e-6).unwrap();
        let want = [p(0.0, 0.0), p(10.0, 0.0), p(10.0, 4.0), p(0.0, 4.0)];
        assert!(
            foot.corners.len() == 4 && foot.corners.iter().zip(want).all(|(a, b)| near(*a, b)),
            "{foot:?}"
        );
        assert!(
            foot.rounds.iter().all(|r| (r - 1.0).abs() < 1e-12) && near(foot.middle, p(5.0, 2.0)),
            "{foot:?}"
        );
        assert!(
            (foot.area - 39.141_592_654).abs() < 1e-9
                && (foot.outer - 5.123_105_626).abs() < 1e-9
                && (foot.inner - 2.0).abs() < 1e-12,
            "{foot:?}"
        );
        let round = foot.sides().unwrap();
        assert!(
            near(round[0].ends[0], p(1.0, 0.0))
                && near(round[0].ends[1], p(9.0, 0.0))
                && near(round[0].about, p(9.0, 1.0)),
            "{round:?}"
        );
        assert!(
            (round[0].length - 8.0).abs() < 1e-12 && (round[1].length - 2.0).abs() < 1e-12,
            "{round:?}"
        );
        let half = core::f64::consts::FRAC_1_SQRT_2;
        assert!(
            near(foot.tips().unwrap()[0], p(9.0 + half, 1.0 - half))
                && near(round[0].arc.unwrap()[2], p(10.0, 1.0)),
            "{round:?}"
        );
        let mut scoop = arcs;
        scoop[0].1 = p(10.0, 0.0);
        assert_eq!(FootOutline::rounded(&sides, &scoop, 0, UP, 1e-6), None);
    }

    /// A square of 3 with one corner rounded by 2 about (1, 1): 9 - 4 + pi = 8.141592654. The corner's square of 4 has its
    /// middle at 2, the quarter disc at 1 + 8 / (3 pi): 8 - (pi + 8 / 3) = 2.191740680 of first moment goes from 13.5, and
    /// the middle is 11.308259320 / 8.141592654 = 1.388949288 along both sides.
    #[test]
    fn the_middle_moves_away_from_one_rounded_corner_w909b() {
        let p = |x: f64, y: f64| [x, y, 0.0];
        let sides = [
            [p(0.0, 0.0), p(3.0, 0.0)],
            [p(3.0, 0.0), p(3.0, 1.0)],
            [p(1.0, 3.0), p(0.0, 3.0)],
            [p(0.0, 3.0), p(0.0, 0.0)],
        ];
        let foot = FootOutline::rounded(
            &sides,
            &[([p(3.0, 1.0), p(1.0, 3.0)], p(1.0, 1.0))],
            0,
            UP,
            1e-6,
        )
        .unwrap();
        assert!(
            (foot.area - 8.141_592_654).abs() < 1e-9
                && near(foot.middle, p(foot.middle[0], foot.middle[0])),
            "{foot:?}"
        );
        assert!((foot.middle[0] - 1.388_949_288).abs() < 1e-8, "{foot:?}");
        assert_eq!(foot.rounds.iter().filter(|r| **r > 0.0).count(), 1);
    }

    /// Four on a circle of radius 5 stand 5 √2 = 7.071067812 apart. Spots 2.6 across on a circle of 13.33 reach from 5.365
    /// to 7.965 off the middle: clear of a hole of radius 5, and held off one of 5.5 to 2.465 across on 13.465. One of 8
    /// leaves none.
    #[test]
    fn places_stand_evenly_round_and_clear_of_a_hole_w909() {
        let places = places_round([1.0, 0.0, 3.0], [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], 5.0, 4);
        let want = [
            [6.0, 0.0, 3.0],
            [1.0, 5.0, 3.0],
            [-4.0, 0.0, 3.0],
            [1.0, -5.0, 3.0],
        ];
        assert!(
            places.len() == 4 && places.iter().zip(want).all(|(a, b)| near(*a, b)),
            "{places:?}"
        );
        assert!(
            (apart_round(10.0, 4) - 7.071_067_812).abs() < 1e-9
                && apart_round(10.0, 1).is_infinite()
        );
        assert_eq!(clear_of_hole(13.33, 2.6, 5.0), Some([13.33, 2.6]));
        let [circle, across] = clear_of_hole(13.33, 2.6, 5.5).unwrap();
        assert!(
            (circle - 13.465).abs() < 1e-9 && (across - 2.465).abs() < 1e-9,
            "{circle} {across}"
        );
        assert_eq!(clear_of_hole(13.33, 2.6, 8.0), None);
    }
}
