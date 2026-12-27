//! The shape of a drilled hole and what lies beside it, for a check of the walls it leaves
//! (#12378): its outline turned about its axis, which way a nearest point lies from it, the
//! points of its wall a ray starts from, and the material left between two parallel holes.
//!
//! A hole's outline is a list of (radius, depth) points from where it starts down to its end,
//! depths along the drilling direction. Every function takes plain values and returns a value,
//! `None` or an empty list where there is no answer; none panics. No outside sources.

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

use cad_values::Vec3;

use crate::Aabb3;
use crate::det::DetMath;
use crate::prelude::*;

/// What a hole is widened to at one of its ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Recess {
    /// A cylinder.
    Bore {
        /// Its radius (mm).
        radius: f64,
        /// How deep it goes (mm).
        depth: f64,
    },
    /// A cone from `radius` down to the hole's own, `half` its half angle, under a cylinder
    /// `above` deep.
    Cone {
        /// Its radius at the wide end (mm).
        radius: f64,
        /// Half the angle of the cone (radians).
        half: f64,
        /// How deep the cylinder above it goes (mm).
        above: f64,
    },
}

/// A hole drilled from `start` to `end`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drilled {
    /// The radius of its bore (mm).
    pub radius: f64,
    /// Where it starts along its axis (mm).
    pub start: f64,
    /// The end of its cylindrical wall.
    pub end: f64,
    /// The recess where it goes in.
    pub near: Option<Recess>,
    /// The recess where it comes out, measured back from `end`.
    pub far: Option<Recess>,
    /// The drill point's half angle; a flat bottom has none.
    pub tip: Option<f64>,
}

impl Drilled {
    /// The hole's outline, cut off at `start` and at `end` (the drill point goes on past it).
    #[must_use]
    pub fn outline(&self) -> Vec<[f64; 2]> {
        let r = self.radius;
        if !(r > 0.0 && self.end > self.start) {
            return Vec::new();
        }
        // The recess's points from the face it is cut into, `h` deep from there.
        let recess = |recess: Option<Recess>| -> Vec<[f64; 2]> {
            match recess {
                Some(Recess::Bore { radius, depth }) if radius > r && depth > 0.0 => {
                    vec![[radius, 0.0], [radius, depth], [r, depth]]
                }
                Some(Recess::Cone {
                    radius,
                    half,
                    above,
                }) if radius > r && half.det_tan() > 0.0 => {
                    let cone = (radius - r) / half.det_tan();
                    let top = above.max(0.0);
                    let mut points = vec![[radius, 0.0]];
                    if top > 0.0 {
                        points.push([radius, top]);
                    }
                    points.push([r, top + cone]);
                    points
                }
                _ => vec![[r, 0.0]],
            }
        };
        let mut points = recess(self.near);
        let far = recess(self.far);
        points.extend(far.iter().rev().map(|[radius, h]| [*radius, self.end - h]));
        // Recesses that meet leave no bore between them: such a hole is refused before this.
        let mut out = clip(&points, self.start, self.end);
        if let Some(half) = self.tip
            && self.far.is_none()
        {
            let height = r / half.det_tan();
            if height.is_finite() && height > r * 1e-6 {
                // A recess cut off by the end is wider than the drill point under it.
                if out.last().is_some_and(|p| p[0] > r) {
                    out.push([r, self.end]);
                }
                out.push([0.0, self.end + height]);
            }
        }
        out
    }
}

/// The part of an outline between the depths `from` and `to`.
fn clip(points: &[[f64; 2]], from: f64, to: f64) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::new();
    for pair in points.windows(2) {
        let [[r0, d0], [r1, d1]] = pair else { continue };
        // One that runs back up is where two recesses meet: none of it is the hole's.
        if d1 < d0 || *d1 < from || *d0 > to {
            continue;
        }
        let at = |d: f64| {
            let d = d.max(from).min(to);
            let r = if d1 > d0 {
                r0 + (r1 - r0) * ((d - d0) / (d1 - d0))
            } else {
                *r0
            };
            [r, d]
        };
        let ends = if d1 > d0 {
            [at(*d0), at(*d1)]
        } else {
            [[*r0, *d0], [*r1, *d1]]
        };
        for p in ends {
            if out.last() != Some(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// The outline closed onto the axis as (radius, height), height against the drilling direction:
/// the region whose turn about the axis is the hole.
#[must_use]
pub fn turned_region(outline: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let (Some(first), Some(last)) = (outline.first(), outline.last()) else {
        return Vec::new();
    };
    let mut out = vec![[0.0, -first[1]]];
    out.extend(outline.iter().map(|[r, d]| [*r, -d]));
    if last[0] > 0.0 {
        out.push([0.0, -last[1]]);
    }
    out
}

/// Which way the nearest point of a face lies from a hole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toward {
    /// Out from the hole's side.
    Side,
    /// On past the hole's end, within 45 degrees of its axis.
    End,
    /// Back towards where it starts, or in towards its axis: nothing the hole leaves standing.
    Neither,
    /// The two points are one: the face crosses the hole's wall.
    Met,
}

/// Which way `to` (on a face) lies from `from` (on the wall of the hole through `start` along the
/// unit `dir`); points within `tol` of each other are one.
#[must_use]
pub fn toward(start: Vec3, dir: Vec3, from: Vec3, to: Vec3, tol: f64) -> Toward {
    let step = to - from;
    let length = step.len();
    if length.is_nan() || length <= tol {
        return Toward::Met;
    }
    let along = step.dot(dir) / length;
    if along > FRAC_1_SQRT_2 {
        return Toward::End;
    }
    let off = from - start;
    let out = off - dir * off.dot(dir);
    if along < -FRAC_1_SQRT_2 || step.dot(out) <= 0.0 {
        Toward::Neither
    } else {
        Toward::Side
    }
}

/// Whether a face of this unit normal is one a hole along `dir` goes in or out through rather
/// than a wall beside it: within 45 degrees of square to the hole.
#[must_use]
pub fn is_opening(normal: Vec3, dir: Vec3) -> bool {
    normal.dot(dir).abs() >= FRAC_1_SQRT_2
}

/// The point halfway between two.
#[must_use]
pub fn halfway(a: Vec3, b: Vec3) -> Vec3 {
    (a + b) * 0.5
}

/// The point of the wall of the hole through `start` along the unit `dir`, `turn` of a whole turn
/// round it at `radius` and `depth`, with the direction straight out from the axis there.
#[must_use]
pub fn wall_point(start: Vec3, dir: Vec3, turn: f64, radius: f64, depth: f64) -> (Vec3, Vec3) {
    let u = dir.any_perp();
    let v = dir.cross(u);
    let angle = turn * TAU;
    let out = u * angle.det_cos() + v * angle.det_sin();
    (start + dir * depth + out * radius, out)
}

/// How far round the hole through `start` along the unit `dir` the point `p` lies, as the `turn`
/// of [`wall_point`]: moved `step` along `towards` first. `None` for a point on the axis.
#[must_use]
pub fn turn_of(start: Vec3, dir: Vec3, p: Vec3, towards: Vec3, step: f64) -> Option<f64> {
    let off = p + towards * step - start;
    let u = dir.any_perp();
    let out = (off - dir * off.dot(dir)).normalized()?;
    Some(out.dot(dir.cross(u)).det_atan2(out.dot(u)) / TAU)
}

/// Whether a face the hole meets at `p`, with the unit normal `normal` out of the material there,
/// is one it comes out through past `end`, the end of its bore: the face looks the way the hole
/// goes, and its plane crosses the axis deeper than the bore reaches.
#[must_use]
pub fn opens_floor(start: Vec3, dir: Vec3, end: f64, p: Vec3, normal: Vec3) -> bool {
    let along = normal.dot(dir);
    along >= FRAC_1_SQRT_2 && (p - start).dot(normal) / along >= end
}

/// How far along the unit `dir` from `at` the farthest corner of `bounds` lies; negative when all
/// of it is behind, and minus infinity for empty bounds.
#[must_use]
pub fn reach(bounds: &Aabb3, at: Vec3, dir: Vec3) -> f64 {
    if bounds.is_empty() {
        return f64::NEG_INFINITY;
    }
    let (near, far) = (bounds.min - at, bounds.max - at);
    (near.x * dir.x).max(far.x * dir.x)
        + (near.y * dir.y).max(far.y * dir.y)
        + (near.z * dir.z).max(far.z * dir.z)
}

/// One stretch of a hole's wall, a cylinder or a cone: its radii at the two depths it runs
/// between.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// Its radius at each end (mm).
    pub radii: [f64; 2],
    /// Where it starts and ends along the hole (mm), the end deeper.
    pub depths: [f64; 2],
}

impl Band {
    /// The point of this stretch at `depth`, `turn` of a whole turn round the hole through `start`
    /// along the unit `dir`, and the direction square to the wall there, out of the hole.
    #[must_use]
    pub fn point(&self, start: Vec3, dir: Vec3, turn: f64, depth: f64) -> (Vec3, Vec3) {
        let [[r0, r1], [d0, d1]] = [self.radii, self.depths];
        let slope = (r1 - r0) / (d1 - d0);
        let (at, out) = wall_point(start, dir, turn, r0 + slope * (depth - d0), depth);
        (at, (out - dir * slope).normalized().unwrap_or(out))
    }
}

/// The stretches of an outline that run down the hole; the flat steps between them have no depth.
#[must_use]
pub fn bands(outline: &[[f64; 2]]) -> Vec<Band> {
    outline
        .windows(2)
        .filter_map(|pair| match pair {
            [[r0, d0], [r1, d1]] if d1 > d0 => Some(Band {
                radii: [*r0, *r1],
                depths: [*d0, *d1],
            }),
            _ => None,
        })
        .collect()
}

/// The radius of an outline at `depth`, the wider one at a step; `None` past its ends.
fn radius_at(outline: &[[f64; 2]], depth: f64) -> Option<f64> {
    outline
        .windows(2)
        .filter_map(|pair| {
            let [[r0, d0], [r1, d1]] = pair else {
                return None;
            };
            if !(*d0 <= depth && depth <= *d1) {
                return None;
            }
            Some(if d1 > d0 {
                r0 + (r1 - r0) * ((depth - d0) / (d1 - d0))
            } else {
                r0.max(*r1)
            })
        })
        .reduce(f64::max)
}

/// The material two holes along the unit `dir`, starting at `a` and `b`, leave between them,
/// measured square to them at the depths both reach, and the middle of it. Zero or less where they
/// run into each other. `None` when they share no depth or lie on one axis.
#[must_use]
pub fn between_holes(
    dir: Vec3,
    (a, outline_a): (Vec3, &[[f64; 2]]),
    (b, outline_b): (Vec3, &[[f64; 2]]),
) -> Option<(f64, Vec3)> {
    let across = b - a;
    let shift = across.dot(dir);
    let flat = across - dir * shift;
    let apart = flat.len();
    let out = flat.normalized()?;
    let mut depths: Vec<f64> = outline_a
        .iter()
        .map(|p| p[1])
        .chain(outline_b.iter().map(|p| p[1] + shift))
        .collect();
    depths.sort_by(f64::total_cmp);
    // Radii run straight between these depths, so the least gap is at one of them. The middles go
    // first, so two plain holes give a point half way down and not one on the face they start on.
    let middles: Vec<f64> = depths
        .windows(2)
        .filter_map(|w| {
            // (none between two that are one depth: that is a depth, not a middle)
            if let [lo, hi] = w
                && hi > lo
            {
                Some((lo + hi) * 0.5)
            } else {
                None
            }
        })
        .collect();
    let mut best: Option<(f64, Vec3)> = None;
    for depth in middles.into_iter().chain(depths) {
        let (Some(ra), Some(rb)) = (
            radius_at(outline_a, depth),
            radius_at(outline_b, depth - shift),
        ) else {
            continue;
        };
        let gap = apart - ra - rb;
        if best.is_none_or(|(least, _)| gap < least - 1e-9) {
            best = Some((gap, a + dir * depth + out * (ra + gap * 0.5)));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drilled(radius: f64, end: f64) -> Drilled {
        Drilled {
            radius,
            start: 0.0,
            end,
            near: None,
            far: None,
            tip: None,
        }
    }

    /// Each kind of hole gives the outline worked out by hand: a counterbore's step, a 90 degree
    /// countersink's cone (as deep as it is wider) under its pocket, a far seat back from the end,
    /// and a 90 degree drill point (as high as its radius).
    #[test]
    fn outlines_follow_the_recesses_and_the_drill_point() {
        let quarter = std::f64::consts::FRAC_PI_4;
        let close = |got: Vec<[f64; 2]>, want: &[[f64; 2]]| {
            assert_eq!(got.len(), want.len(), "{got:?}");
            for (g, w) in got.iter().zip(want) {
                assert!(
                    (g[0] - w[0]).abs() < 1e-12 && (g[1] - w[1]).abs() < 1e-12,
                    "{got:?}, not {want:?}"
                );
            }
        };
        close(drilled(2.0, 10.0).outline(), &[[2.0, 0.0], [2.0, 10.0]]);
        close(
            Drilled {
                tip: Some(quarter),
                ..drilled(2.0, 10.0)
            }
            .outline(),
            &[[2.0, 0.0], [2.0, 10.0], [0.0, 12.0]],
        );
        let bore = Some(Recess::Bore {
            radius: 4.0,
            depth: 3.0,
        });
        close(
            Drilled {
                near: bore,
                ..drilled(2.0, 10.0)
            }
            .outline(),
            &[[4.0, 0.0], [4.0, 3.0], [2.0, 3.0], [2.0, 10.0]],
        );
        close(
            Drilled {
                far: bore,
                ..drilled(2.0, 10.0)
            }
            .outline(),
            &[[2.0, 0.0], [2.0, 7.0], [4.0, 7.0], [4.0, 10.0]],
        );
        let cone = Some(Recess::Cone {
            radius: 5.0,
            half: quarter,
            above: 1.0,
        });
        close(
            Drilled {
                near: cone,
                ..drilled(2.0, 10.0)
            }
            .outline(),
            &[[5.0, 0.0], [5.0, 1.0], [2.0, 4.0], [2.0, 10.0]],
        );
        // A cone cut off by the end, and a start below the face.
        close(
            Drilled {
                near: cone,
                start: 0.5,
                ..drilled(2.0, 3.0)
            }
            .outline(),
            &[[5.0, 0.5], [5.0, 1.0], [3.0, 3.0]],
        );
        // With a drill point under it: the point starts at the bore's radius, not at the cone's.
        close(
            Drilled {
                near: cone,
                tip: Some(quarter),
                ..drilled(2.0, 3.0)
            }
            .outline(),
            &[[5.0, 0.0], [5.0, 1.0], [3.0, 3.0], [2.0, 3.0], [0.0, 5.0]],
        );
        assert!(drilled(0.0, 10.0).outline().is_empty() && drilled(2.0, 0.0).outline().is_empty());
    }

    /// The wall between two holes is what is left square to them, at the widest depth both reach:
    /// under counterbores set at different heights it is the bores', and holes that share no depth
    /// have none.
    #[test]
    fn two_holes_leave_the_wall_between_them() {
        let bore = Drilled {
            near: Some(Recess::Bore {
                radius: 4.0,
                depth: 3.0,
            }),
            ..drilled(2.0, 10.0)
        }
        .outline();
        let gap =
            |b: Vec3| between_holes(Vec3::new(0.0, 0.0, -1.0), (Vec3::ZERO, &bore), (b, &bore));
        let (side, at) = gap(Vec3::new(10.0, 0.0, 0.0)).unwrap();
        assert!(
            (side - 2.0).abs() < 1e-12 && (at - Vec3::new(5.0, 0.0, -1.5)).len() < 1e-12,
            "{side} at {at:?}"
        );
        // The second starts 5 mm lower: its counterbore stands beside the first one's bore.
        assert!((gap(Vec3::new(10.0, 0.0, -5.0)).unwrap().0 - 4.0).abs() < 1e-12);
        assert!(gap(Vec3::new(7.0, 0.0, 0.0)).unwrap().0 < 0.0);
        assert!(gap(Vec3::new(10.0, 0.0, -30.0)).is_none() && gap(Vec3::ZERO).is_none());
    }

    /// A cone's stretch gives the point at its radius for the depth and the direction square to the
    /// cone; a point of the wall gives back its own turn; and only a face that looks down and
    /// crosses the axis past the bore's end opens the floor.
    #[test]
    fn stretches_of_the_wall_and_the_floor_under_them() {
        let dir = Vec3::new(0.0, 0.0, -1.0);
        let outline = [[4.0, 0.0], [2.0, 2.0], [2.0, 9.0], [0.0, 11.0]];
        let all = bands(&outline);
        assert_eq!(all.len(), 3);
        let half = std::f64::consts::FRAC_1_SQRT_2;
        for (band, depth, radius, down) in [
            (0, 1.0, 3.0, half),
            (1, 5.0, 2.0, 0.0),
            (2, 10.0, 1.0, half),
        ] {
            let (at, out) = all[band].point(Vec3::ZERO, dir, 0.3, depth);
            let (want, round) = wall_point(Vec3::ZERO, dir, 0.3, radius, depth);
            assert!((at - want).len() < 1e-12, "{at:?}, not {want:?}");
            assert!(
                (out.dot(dir) - down).abs() < 1e-12 && out.dot(round) > 0.5,
                "{out:?}"
            );
            let turn = turn_of(Vec3::ZERO, dir, at, Vec3::ZERO, 0.0).unwrap();
            assert!((turn - 0.3).abs() < 1e-12, "{turn}");
        }
        assert!(turn_of(Vec3::ZERO, dir, dir * 3.0, Vec3::ZERO, 0.0).is_none());
        let slab = Aabb3 {
            min: Vec3::new(-1.0, -1.0, -20.0),
            max: Vec3::new(1.0, 1.0, -5.0),
        };
        assert!((reach(&slab, Vec3::ZERO, dir) - 20.0).abs() < 1e-12);
        assert!(reach(&slab, Vec3::ZERO, dir * -1.0) < 0.0);
        let down = |z: f64, normal: Vec3| {
            opens_floor(Vec3::ZERO, dir, 9.0, Vec3::new(1.0, 0.0, z), normal)
        };
        assert!(down(-10.0, dir), "past the bore, by the drill point");
        assert!(!down(-4.0, dir), "the far side of a wall on the way");
        assert!(!down(-10.0, dir * -1.0), "a face it goes in through");
        assert!(!down(-10.0, Vec3::new(1.0, 0.0, 0.0)), "a wall beside it");
    }

    /// A nearest point counts as the hole's side only out from the axis, as its end only within 45
    /// degrees of it, and an earlier, narrower hole on the same axis as neither.
    #[test]
    fn a_nearest_point_lies_beside_past_or_inside_the_hole() {
        let dir = Vec3::new(0.0, 0.0, -1.0);
        let from = Vec3::new(3.0, 0.0, -5.0);
        let look = |to: Vec3| toward(Vec3::ZERO, dir, from, to, 1e-6);
        assert_eq!(look(Vec3::new(4.0, 0.0, -5.0)), Toward::Side);
        assert_eq!(look(Vec3::new(3.5, 0.0, -7.0)), Toward::End);
        assert_eq!(look(Vec3::new(3.0, 0.0, 0.0)), Toward::Neither);
        assert_eq!(look(Vec3::new(2.0, 0.0, -5.0)), Toward::Neither);
        assert_eq!(look(from), Toward::Met);
        assert!(
            is_opening(Vec3::new(0.0, 0.6, 0.8), dir) && !is_opening(Vec3::new(0.0, 0.8, 0.6), dir)
        );
        let (p, out) = wall_point(Vec3::ZERO, dir, 0.3, 2.0, 4.0);
        assert!(
            (p.z + 4.0).abs() < 1e-12
                && (out.len() - 1.0).abs() < 1e-12
                && ((p.x * p.x + p.y * p.y).sqrt() - 2.0).abs() < 1e-12
        );
    }
}
