//! Places in a flat face for a row, a grid or a circle of equal parts, on a round one for a row or a grid, and the sizes of a
//! foot they need.

use crate::det::DetMath;
use crate::prelude::*;
use cad_values::Vec3;

/// The most places one layout gives.
pub const MAX_PLACES: usize = 1000;

/// Two unit directions in the plane square to `up`: `along` laid into it, and the one a quarter turn left of
/// that seen from `up`. With no `along`, X is laid into it, or Y where the plane is square to X. `None` for an
/// `up` with no length or an `along` that is square to the plane.
#[must_use]
pub fn axes(up: Vec3, along: Option<Vec3>) -> Option<[Vec3; 2]> {
    let up = up.normalized()?;
    let laid = |v: Vec3| {
        let v = v.normalized()?;
        let flat = v - up * v.dot(up);
        if flat.len() > 1e-6 {
            flat.normalized()
        } else {
            None
        }
    };
    let u = match along {
        Some(along) => laid(along)?,
        None => laid(Vec3::X).or_else(|| laid(Vec3::Y))?,
    };
    Some([u, up.cross(u)])
}

/// The way the longest of the straight `lines` runs, the first of several as long; its largest component is
/// positive, so it does not depend on which end a line starts at. `None` without a line that has a length.
#[must_use]
pub fn longest(lines: &[[Vec3; 2]]) -> Option<Vec3> {
    let mut best: Option<(f64, Vec3)> = None;
    for [a, b] in lines {
        let way = *b - *a;
        if way.len() > best.map_or(0.0, |(l, _)| l + 1e-6) {
            best = Some((way.len(), way));
        }
    }
    let way = best?.1.normalized()?;
    let mut most = 0.0_f64;
    for v in [way.x, way.y, way.z] {
        if v.abs() > most.abs() + 1e-9 {
            most = v;
        }
    }
    Some(if most < 0.0 { -way } else { way })
}

/// The places of a grid of `count` by `pitch` along `axes`, the first at `at`, row by row. A row is a grid of
/// `[n, 1]`. `None` for no place, more than [`MAX_PLACES`], or a pitch that is not finite, or zero where used.
#[must_use]
pub fn grid(at: Vec3, axes: [Vec3; 2], count: [usize; 2], pitch: [f64; 2]) -> Option<Vec<Vec3>> {
    let total = count[0].checked_mul(count[1])?;
    let good = count
        .iter()
        .zip(pitch)
        .all(|(&n, p)| p.is_finite() && (n == 1 || p != 0.0));
    if total == 0 || total > MAX_PLACES || !good {
        return None;
    }
    let step = |way: Vec3, pitch: f64, i: usize| way * (pitch * i as f64);
    let place = |n: usize| {
        at + step(axes[0], pitch[0], n % count[0]) + step(axes[1], pitch[1], n / count[0])
    };
    Some((0..total).map(place).collect())
}

/// `count` places evenly round the circle of `radius` about `middle`, the first `start_deg` from the first of
/// `axes` towards the second. `None` as [`grid`], or for a radius that is not finite and positive.
#[must_use]
pub fn circle(
    middle: Vec3,
    axes: [Vec3; 2],
    radius: f64,
    count: usize,
    start_deg: f64,
) -> Option<Vec<Vec3>> {
    if count == 0
        || count > MAX_PLACES
        || !(radius.is_finite() && radius > 0.0 && start_deg.is_finite())
    {
        return None;
    }
    let place = |i: usize| {
        let (sin, cos) = (start_deg.to_radians() + std::f64::consts::TAU * i as f64 / count as f64)
            .det_sin_cos();
        middle + axes[0] * (radius * cos) + axes[1] * (radius * sin)
    };
    Some((0..count).map(place).collect())
}

/// A round face, a cylinder's, that parts stand on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoundSide {
    /// A point of its axis.
    on: Vec3,
    /// Its axis, unit.
    axis: Vec3,
    radius: f64,
    /// The material lies inside it: a bar's or a tube's outside, not a bore's wall.
    outside: bool,
}

impl RoundSide {
    /// The cylinder of `radius` about `axis` through `on`, whose face looks along `n` at its point `at`. `None` for an
    /// axis with no length, a radius that is not finite and positive, or an `at` on the axis.
    #[must_use]
    pub fn new(on: Vec3, axis: Vec3, radius: f64, at: Vec3, n: Vec3) -> Option<Self> {
        let axis = axis.normalized()?;
        if !(radius.is_finite() && radius > 0.0) {
            return None;
        }
        let side = Self {
            on,
            axis,
            radius,
            outside: true,
        };
        let outside = side.out(at)?.dot(n) > 0.0;
        Some(Self { outside, ..side })
    }

    /// Its axis, unit.
    #[must_use]
    pub fn axis(&self) -> Vec3 {
        self.axis
    }

    /// The point of the axis beside `p`.
    fn middle(&self, p: Vec3) -> Vec3 {
        self.on + self.axis * (p - self.on).dot(self.axis)
    }

    /// The unit way from the axis to `p`.
    fn out(&self, p: Vec3) -> Option<Vec3> {
        (p - self.middle(p)).normalized()
    }

    /// `p` laid square onto the face; `None` on the axis.
    #[must_use]
    pub fn lay(&self, p: Vec3) -> Option<Vec3> {
        Some(self.middle(p) + self.out(p)? * self.radius)
    }

    /// The unit way out of the material at `p`; `None` on the axis.
    #[must_use]
    pub fn up(&self, p: Vec3) -> Option<Vec3> {
        let out = self.out(p)?;
        Some(if self.outside { out } else { -out })
    }

    /// Whether a round foot of the radius `foot`, with a weld `wide` from its middle and `high`, stands on it: the face
    /// turns away under it by an eighth of a turn at most, and in a hollow it does not rise past the weld.
    #[must_use]
    pub fn holds(&self, foot: f64, [wide, high]: [f64; 2]) -> bool {
        let r = self.radius;
        wide.max(foot) <= std::f64::consts::FRAC_1_SQRT_2 * r
            && (self.outside || r - (r * r - foot * foot).sqrt() < high)
    }

    /// The places of [`grid`] on the face, the first at `at`. Its first way runs along the axis or round it, whichever
    /// `along` is nearer to, its second the other; round it the pitch is measured on the face. `None` as [`grid`], for an
    /// `at` on the axis, or an `along` square to the face.
    #[must_use]
    pub fn grid(
        &self,
        at: Vec3,
        along: Vec3,
        count: [usize; 2],
        pitch: [f64; 2],
    ) -> Option<Vec<Vec3>> {
        let (middle, out) = (self.middle(at), self.out(at)?);
        // (the way a growing angle goes at `at`)
        let round = self.axis.cross(out);
        let [u, v] = axes(self.up(at)?, Some(along))?;
        let lengthwise = u.dot(self.axis).abs() >= u.dot(round).abs();
        let place = |step: Vec3| {
            let (length, way, arc, turn) = if lengthwise {
                (step.x, u, step.y, v)
            } else {
                (step.y, v, step.x, u)
            };
            let signed = |by: f64, way: Vec3, of: Vec3| if way.dot(of) < 0.0 { -by } else { by };
            let (sin, cos) = (signed(arc, turn, round) / self.radius).det_sin_cos();
            middle
                + self.axis * signed(length, way, self.axis)
                + (out * cos + round * sin) * self.radius
        };
        let steps = grid(Vec3::ZERO, [Vec3::X, Vec3::Y], count, pitch)?;
        Some(steps.into_iter().map(place).collect())
    }
}

/// How far `p` stands over the plane through `at` square to the unit `up`.
#[must_use]
pub fn level(at: Vec3, up: Vec3, p: Vec3) -> f64 {
    (p - at).dot(up)
}

/// The point `by` from `from` on the way to `to`; `from` itself where the two are one point.
#[must_use]
pub fn towards(from: Vec3, to: Vec3, by: f64) -> Vec3 {
    (to - from).normalized().map_or(from, |way| from + way * by)
}

/// Across the corners of a regular polygon of `sides`, `af` across its flats, for an even number of sides.
#[must_use]
pub fn across_corners(af: f64, sides: u32) -> f64 {
    af / (std::f64::consts::PI / f64::from(sides.max(3))).det_cos()
}

/// The diagonal of a rectangle of `a` by `b`.
#[must_use]
pub fn diagonal(a: f64, b: f64) -> f64 {
    a.det_hypot(b)
}

/// The corners of the smallest convex outline round `points` in a plane, in order round it. Fewer than three where the
/// points lie on one line; a point that is not finite is left out.
#[must_use]
pub fn convex_round(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let finite = |p: &[f64; 2]| p[0].is_finite() && p[1].is_finite();
    let mut points: Vec<[f64; 2]> = points.iter().copied().filter(finite).collect();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    let half = |points: &mut dyn Iterator<Item = [f64; 2]>| {
        let mut half: Vec<[f64; 2]> = Vec::new();
        for p in points {
            while let [.., a, b] = half.as_slice() {
                if (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) > 0.0 {
                    break;
                }
                half.pop();
            }
            half.push(p);
        }
        // (the last one begins the other half)
        half.pop();
        half
    };
    let mut round = half(&mut points.iter().copied());
    round.extend(half(&mut points.iter().rev().copied()));
    round
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square with its middle, a point on a side and a corner twice: its four corners, once round.
    #[test]
    fn a_convex_outline_has_the_outer_corners_only() {
        let square = [
            [0.0, 0.0],
            [2.0, 2.0],
            [1.0, 1.0],
            [2.0, 0.0],
            [1.0, 0.0],
            [0.0, 2.0],
            [2.0, 2.0],
        ];
        assert_eq!(
            convex_round(&square),
            [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]
        );
        assert!(convex_round(&[[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]]).len() < 3);
        assert!(convex_round(&[[f64::NAN, 0.0]]).is_empty());
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        a.dist(b) < 1e-9
    }

    /// In the top face X and Y; in a face looking along X, X has no way in it: Y, and Z left of it (X x Y = Z).
    /// A slanted `along` is laid flat; one straight up has nothing to lay.
    #[test]
    fn axes_lie_in_the_face() {
        let [u, v] = axes(Vec3::Z * 2.0, None).unwrap();
        assert!(near(u, Vec3::X) && near(v, Vec3::Y));
        let [u, v] = axes(Vec3::X, None).unwrap();
        assert!(near(u, Vec3::Y) && near(v, Vec3::Z));
        let [u, v] = axes(Vec3::Z, Some(Vec3::new(0.0, 3.0, 4.0))).unwrap();
        assert!(near(u, Vec3::Y) && near(v, -Vec3::X));
        assert!(axes(Vec3::Z, Some(Vec3::Z)).is_none() && axes(Vec3::ZERO, None).is_none());
    }

    /// 5 is longer than 4 and drawn backwards, so it is turned to +X; the other 5 comes later.
    #[test]
    fn the_longest_line_gives_the_way() {
        let line = |a: [f64; 3], b: [f64; 3]| [Vec3::from(a), Vec3::from(b)];
        let lines = [
            line([0.0; 3], [0.0, 4.0, 0.0]),
            line([5.0, 4.0, 0.0], [0.0, 4.0, 0.0]),
            line([0.0; 3], [0.0, 0.0, 5.0]),
        ];
        assert!(near(longest(&lines).unwrap(), Vec3::X));
        assert!(longest(&[]).is_none() && longest(&[line([1.0; 3], [1.0; 3])]).is_none());
    }

    /// 3 by 2 at 20 and 30 from (1, 2): the fifth is the second of the second row, (21, 32).
    #[test]
    fn a_grid_goes_row_by_row() {
        let xy = [Vec3::X, Vec3::Y];
        let at = Vec3::new(1.0, 2.0, 0.0);
        let places = grid(at, xy, [3, 2], [20.0, 30.0]).unwrap();
        assert_eq!(places.len(), 6);
        assert!(
            near(places[2], Vec3::new(41.0, 2.0, 0.0))
                && near(places[4], Vec3::new(21.0, 32.0, 0.0))
        );
        assert_eq!(grid(at, xy, [4, 1], [20.0, 0.0]).unwrap().len(), 4);
        assert!(
            grid(at, xy, [2, 2], [20.0, 0.0]).is_none()
                && grid(at, xy, [0, 1], [1.0, 1.0]).is_none()
        );
        assert!(grid(at, xy, [40, 26], [5.0, 5.0]).is_none(), "1040 places");
    }

    /// A bar of radius 20 along X, the first place on its crown. A pitch of 10 pi is a quarter turn: along +Y it goes to
    /// (0, 20, 0), and its second way is along the bar (up Z x Y = -X). A foot of 4.5 with a weld 14.2 wide is past
    /// 20 / sqrt 2 = 14.142. In a bore of 20 the wall rises 20 - sqrt(400 - 4.5^2) = 0.513 over that foot.
    #[test]
    fn a_grid_runs_along_and_round_a_bar_w979zzk() {
        let crown = Vec3::new(0.0, 0.0, 20.0);
        let side = |n: Vec3| RoundSide::new(Vec3::ZERO, Vec3::X, 20.0, crown, n).unwrap();
        let bar = side(Vec3::Z);
        let quarter = 10.0 * std::f64::consts::PI;
        let round = bar.grid(crown, Vec3::Y, [2, 2], [quarter, 7.0]).unwrap();
        let wanted = [
            crown,
            Vec3::new(0.0, 20.0, 0.0),
            Vec3::new(-7.0, 0.0, 20.0),
            Vec3::new(-7.0, 20.0, 0.0),
        ];
        assert!(round.len() == 4 && round.iter().zip(wanted).all(|(a, b)| near(*a, b)));
        let row = bar.grid(crown, -Vec3::X, [3, 1], [5.0, 0.0]).unwrap();
        assert!(near(row[2], Vec3::new(-10.0, 0.0, 20.0)));
        assert!(bar.grid(crown, Vec3::Z, [2, 1], [5.0, 0.0]).is_none());
        assert!(bar.holds(4.5, [14.1, 0.1]) && !bar.holds(4.5, [14.2, 0.1]));
        let bore = side(-Vec3::Z);
        assert!(bore.holds(4.5, [5.0, 0.52]) && !bore.holds(4.5, [5.0, 0.51]));
        assert!(near(bore.up(crown).unwrap(), -Vec3::Z));
    }

    /// 4 on a radius of 10 from 90 degrees: (0, 10), (-10, 0), (0, -10), (10, 0).
    #[test]
    fn a_circle_starts_at_its_angle() {
        let places = circle(Vec3::ZERO, [Vec3::X, Vec3::Y], 10.0, 4, 90.0).unwrap();
        let wanted = [
            [0.0, 10.0, 0.0],
            [-10.0, 0.0, 0.0],
            [0.0, -10.0, 0.0],
            [10.0, 0.0, 0.0],
        ];
        assert!(places.iter().zip(wanted).all(|(p, w)| near(*p, w.into())));
        assert!(circle(Vec3::ZERO, [Vec3::X, Vec3::Y], 0.0, 4, 0.0).is_none());
    }

    /// Square: 10 x 1.41421 = 14.1421. Hexagon 14: 14 / 0.866025 = 16.1658. 3 and 4: 5.
    #[test]
    fn sizes_of_a_foot() {
        assert!((across_corners(10.0, 4) - 14.1421).abs() < 1e-4);
        assert!((across_corners(14.0, 6) - 16.1658).abs() < 1e-4);
        assert!((diagonal(3.0, 4.0) - 5.0).abs() < 1e-12);
        assert!((level(Vec3::Z, Vec3::Z, Vec3::new(7.0, 7.0, 4.0)) - 3.0).abs() < 1e-12);
        assert!(
            near(towards(Vec3::X, Vec3::X * 9.0, 2.0), Vec3::X * 3.0)
                && near(towards(Vec3::X, Vec3::X, 2.0), Vec3::X)
        );
    }
}
