//! The shape of a drilled hole and what lies beside it, for a check of the walls it leaves
//! (#12378): its outline turned about its axis, which way a nearest point lies from it, the
//! points of its wall a ray starts from, and the material left between two parallel holes.
//!
//! A hole's outline is a list of (radius, depth) points from where it starts down to its end,
//! depths along the drilling direction. Every function takes plain values and returns a value,
//! `None` or an empty list where there is no answer; none panics. No outside sources.

use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2, TAU};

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
    /// A cylinder with two printed bridge layers under its floor, as the least round shape that
    /// holds them: a slot as long as the cylinder is wide, then a square.
    Bridged {
        /// The cylinder's radius (mm).
        radius: f64,
        /// How deep the cylinder goes (mm).
        depth: f64,
        /// How thick each layer is (mm).
        layer: f64,
        /// Half the side of the square (mm).
        half: f64,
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
                Some(Recess::Bridged {
                    radius,
                    depth,
                    layer,
                    half,
                }) if radius > r && depth > 0.0 && layer > 0.0 => {
                    let corner = (half * SQRT_2).max(r).min(radius);
                    let (slot, square) = (depth + layer, depth + 2.0 * layer);
                    vec![
                        [radius, 0.0],
                        [radius, slot],
                        [corner, slot],
                        [corner, square],
                        [r, square],
                    ]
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

/// How deep the bore of a drilled hole goes when its drill, `drill` in radius with the half angle
/// `half` (radians) at its point, is sunk to `depth` and the bore is `bore` in radius: where the
/// drill point is as wide as the bore.
#[must_use]
pub fn drill_shoulder(depth: f64, drill: f64, bore: f64, half: f64) -> f64 {
    depth + (drill - bore) / half.det_tan()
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

/// Whether a hole along `dir` comes out sideways where it leaves the material through a face of
/// this unit normal, rather than starting in it: the face runs along the hole or faces away from
/// where it comes, but for a slope of about 14 degrees (a quarter), which a drafted wall has.
#[must_use]
pub fn is_beside(normal: Vec3, dir: Vec3) -> bool {
    normal.dot(dir) > -0.25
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

/// A piece of the wall two parallel holes leave between them: over it the width changes evenly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Between {
    /// The width at each end of the piece (mm), square to the holes; zero or less where they run
    /// into each other.
    pub widths: [f64; 2],
    /// The point half way between the two holes at each end.
    pub middles: [Vec3; 2],
    /// The unit direction from the first hole straight to the second.
    pub out: Vec3,
}

impl Between {
    /// The least width over the parts `from` to `to` of the piece, 0 being its first end and 1 its
    /// second.
    #[must_use]
    pub fn least(&self, [from, to]: [f64; 2]) -> f64 {
        self.width(from).min(self.width(to))
    }

    /// The width at the part `at` of the piece.
    #[must_use]
    pub fn width(&self, at: f64) -> f64 {
        let [a, b] = self.widths;
        a + (b - a) * at
    }

    /// The line from the first hole straight to the second at the part `at` of the piece.
    #[must_use]
    pub fn across(&self, at: f64) -> [Vec3; 2] {
        let [a, b] = self.middles;
        let (middle, half) = (a + (b - a) * at, self.out * (self.width(at) * 0.5));
        [middle - half, middle + half]
    }
}

/// The wall two holes along the unit `dir`, starting at `a` and `b`, leave between them at the
/// depths both reach, piece by piece down the holes. Empty when they share no depth or lie on one
/// axis.
#[must_use]
pub fn between_holes(
    dir: Vec3,
    (a, outline_a): (Vec3, &[[f64; 2]]),
    (b, outline_b): (Vec3, &[[f64; 2]]),
) -> Vec<Between> {
    let across = b - a;
    let shift = across.dot(dir);
    let flat = across - dir * shift;
    let apart = flat.len();
    let Some(out) = flat.normalized() else {
        return Vec::new();
    };
    let mut depths: Vec<f64> = outline_a
        .iter()
        .map(|p| p[1])
        .chain(outline_b.iter().map(|p| p[1] + shift))
        .collect();
    depths.sort_by(f64::total_cmp);
    // Radii run straight between these depths. Each is read at the quarters, inside the piece, and
    // carried on to its ends: at a step the ends of two pieces have a radius each.
    depths
        .windows(2)
        .filter_map(|pair| {
            let [lo, hi] = pair else { return None };
            let deep = hi - lo;
            if deep <= 1e-9 {
                return None;
            }
            let ends = |outline: &[[f64; 2]], from: f64| -> Option<[f64; 2]> {
                let first = radius_at(outline, lo + deep * 0.25 - from)?;
                let second = radius_at(outline, lo + deep * 0.75 - from)?;
                let half = (second - first) * 0.5;
                Some([first - half, second + half])
            };
            let ([a0, a1], [b0, b1]) = (ends(outline_a, 0.0)?, ends(outline_b, shift)?);
            let widths = [apart - a0 - b0, apart - a1 - b1];
            let middle =
                |depth: f64, ra: f64, width: f64| a + dir * depth + out * (ra + width * 0.5);
            let middles = [middle(*lo, a0, widths[0]), middle(*hi, a1, widths[1])];
            Some(Between {
                widths,
                middles,
                out,
            })
        })
        .collect()
}

/// The shortest lines between the sides two parallel holes turn to each other that run between two
/// depths, as between the edges of two recesses one lower than the other: each under `least` long,
/// with its length, the shortest first. [`between_holes`] has the lines square to the holes.
#[must_use]
pub fn slanted_gaps(
    dir: Vec3,
    (a, outline_a): (Vec3, &[[f64; 2]]),
    (b, outline_b): (Vec3, &[[f64; 2]]),
    least: f64,
) -> Vec<(f64, [Vec3; 2])> {
    let across = b - a;
    let shift = across.dot(dir);
    let flat = across - dir * shift;
    let apart = flat.len();
    let Some(out) = flat.normalized() else {
        return Vec::new();
    };
    // Both outlines in the plane of the two axes: how far out from the first one, and how deep.
    // The points nearest to each other lie in it, as each hole is round about its own axis.
    let side_a: Vec<[f64; 2]> = outline_a.to_vec();
    let side_b: Vec<[f64; 2]> = outline_b
        .iter()
        .map(|[r, d]| [apart - r, d + shift])
        .collect();
    let mut found: Vec<(f64, [Vec3; 2])> = Vec::new();
    // Two pieces that do not cross are nearest to each other at an end of one of them.
    for (ends, side, swap) in [(&side_a, &side_b, false), (&side_b, &side_a, true)] {
        for end in ends {
            for pair in side.windows(2) {
                let [from, to] = pair else { continue };
                let near = nearest_on(*end, *from, *to);
                let [p, q] = if swap { [near, *end] } else { [*end, near] };
                let (wide, deep) = (q[0] - p[0], q[1] - p[1]);
                let length = (wide * wide + deep * deep).sqrt();
                if wide > 0.0 && deep.abs() > 1e-6 && length < least {
                    let at = |[x, d]: [f64; 2]| a + dir * d + out * x;
                    found.push((length, [at(p), at(q)]));
                }
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.dedup();
    found
}

/// The point of the piece `from` to `to` nearest to `p`.
fn nearest_on(p: [f64; 2], from: [f64; 2], to: [f64; 2]) -> [f64; 2] {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let square = dx * dx + dy * dy;
    let along = (p[0] - from[0]) * dx + (p[1] - from[1]) * dy;
    if along <= 0.0 || square <= 0.0 {
        from
    } else if along >= square {
        to
    } else {
        let part = along / square;
        [from[0] + dx * part, from[1] + dy * part]
    }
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
        // Bridge layers of 0.5 mm: as wide as the counterbore, then to the corners of the square.
        let bridged = |half: f64| Drilled {
            near: Some(Recess::Bridged {
                radius: 4.0,
                depth: 3.0,
                layer: 0.5,
                half,
            }),
            ..drilled(2.0, 10.0)
        };
        let corner = 2.1 * SQRT_2;
        close(
            bridged(2.1).outline(),
            &[
                [4.0, 0.0],
                [4.0, 3.5],
                [corner, 3.5],
                [corner, 4.0],
                [2.0, 4.0],
                [2.0, 10.0],
            ],
        );
        // (corners past the counterbore's wall are cut off by it, as far as is looked at)
        assert!(bridged(3.9).outline().iter().all(|p| p[0] <= 4.0));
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
        let wall =
            |b: Vec3| between_holes(Vec3::new(0.0, 0.0, -1.0), (Vec3::ZERO, &bore), (b, &bore));
        let pieces = wall(Vec3::new(10.0, 0.0, 0.0));
        // Down to the counterbores' floor, and from there to the end.
        assert_eq!(pieces.len(), 2, "{pieces:?}");
        for (piece, width, depths) in [(pieces[0], 2.0, [0.0, 3.0]), (pieces[1], 6.0, [3.0, 10.0])]
        {
            for (i, depth) in depths.into_iter().enumerate() {
                let middle = Vec3::new(5.0, 0.0, -depth);
                assert!(
                    (piece.widths[i] - width).abs() < 1e-12
                        && (piece.middles[i] - middle).len() < 1e-12,
                    "{piece:?}, not {width} at {middle:?}"
                );
            }
        }
        let least = |b: Vec3| {
            wall(b)
                .iter()
                .map(|p| p.least([0.0, 1.0]))
                .fold(f64::INFINITY, f64::min)
        };
        // The second starts 5 mm lower: its counterbore stands beside the first one's bore.
        assert!((least(Vec3::new(10.0, 0.0, -5.0)) - 4.0).abs() < 1e-12);
        assert!(least(Vec3::new(7.0, 0.0, 0.0)) < 0.0);
        assert!(wall(Vec3::new(10.0, 0.0, -30.0)).is_empty() && wall(Vec3::ZERO).is_empty());
        // Beside a cone the width grows down the piece, and a part of it has its own least one.
        let sink = Drilled {
            near: Some(Recess::Cone {
                radius: 4.0,
                half: std::f64::consts::FRAC_PI_4,
                above: 0.0,
            }),
            ..drilled(2.0, 10.0)
        }
        .outline();
        let down = Vec3::new(0.0, 0.0, -1.0);
        let pieces = between_holes(down, (Vec3::ZERO, &sink), (Vec3::new(9.0, 0.0, 0.0), &sink));
        assert!(
            (pieces[0].least([0.0, 1.0]) - 1.0).abs() < 1e-12
                && (pieces[0].least([0.5, 1.0]) - 3.0).abs() < 1e-12,
            "{pieces:?}"
        );
    }

    /// Two recesses one lower than the other are nearest between their edges: 9 mm apart with
    /// counterbores of 4 mm radius, the floor of one at 3 mm and the top of the other at 4 mm leave
    /// 1 mm across and 1 mm down, so the square root of 2. At one depth the lines run straight
    /// across, and are left to `between_holes`. The line across a piece ends on both holes.
    #[test]
    fn the_wall_between_the_edges_of_two_recesses_runs_slanted() {
        let bore = Drilled {
            near: Some(Recess::Bore {
                radius: 4.0,
                depth: 3.0,
            }),
            ..drilled(2.0, 10.0)
        }
        .outline();
        let down = Vec3::new(0.0, 0.0, -1.0);
        let lines =
            |b: Vec3, least: f64| slanted_gaps(down, (Vec3::ZERO, &bore), (b, &bore), least);
        let low = lines(Vec3::new(9.0, 0.0, -4.0), 2.0);
        let (length, [from, to]) = low[0];
        assert!((length - SQRT_2).abs() < 1e-12, "{low:?}");
        assert!((from - Vec3::new(4.0, 0.0, -3.0)).len() < 1e-12, "{low:?}");
        assert!((to - Vec3::new(5.0, 0.0, -4.0)).len() < 1e-12, "{low:?}");
        assert!(lines(Vec3::new(9.0, 0.0, -4.0), 1.4).is_empty());
        assert!(
            lines(Vec3::new(9.0, 0.0, 0.0), 1.4)
                .iter()
                .all(|l| l.0 > 1.0)
        );
        assert!(lines(Vec3::ZERO, 2.0).is_empty(), "on one axis");
        let level = between_holes(down, (Vec3::ZERO, &bore), (Vec3::new(9.0, 0.0, 0.0), &bore));
        let [from, to] = level[0].across(0.5);
        assert!((from - Vec3::new(4.0, 0.0, -1.5)).len() < 1e-12, "{from:?}");
        assert!((to - Vec3::new(5.0, 0.0, -1.5)).len() < 1e-12, "{to:?}");
        // A bore 0.5 mm wider than its drill stops where the point of 45 degrees is as wide.
        let deep = drill_shoulder(10.0, 2.0, 2.5, std::f64::consts::FRAC_PI_4);
        assert!((deep - 9.5).abs() < 1e-12, "{deep}");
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
        let half = FRAC_1_SQRT_2;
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
        // An upright wall, one of 5 degrees of draft and an overhang; not a slope to drill into.
        assert!(
            [0.0, 0.0872, -0.5]
                .iter()
                .all(|z| is_beside(Vec3::new(0.0, 1.0, *z), dir))
        );
        assert!(
            !is_beside(Vec3::new(0.0, 0.8, 0.6), dir) && !is_beside(Vec3::new(0.0, 0.0, 1.0), dir)
        );
        let (p, out) = wall_point(Vec3::ZERO, dir, 0.3, 2.0, 4.0);
        assert!(
            (p.z + 4.0).abs() < 1e-12
                && (out.len() - 1.0).abs() < 1e-12
                && ((p.x * p.x + p.y * p.y).sqrt() - 2.0).abs() < 1e-12
        );
    }
}
