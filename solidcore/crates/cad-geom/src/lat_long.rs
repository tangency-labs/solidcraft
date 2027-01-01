//! Everything seen from one point, laid out as a latitude-longitude map: which direction a texel of
//! the map looks in ([`LatLong`]), how a map of another size or turn shares out over its texels
//! ([`band_shares`], [`turn_shares`]), and what a flat rectangle, a round disc or a spot cone covers
//! there ([`SeenRectangle`], [`SeenDisc`], [`cone_share`]).
//!
//! +Z is at the top of the map. Its first column starts at +X, and the columns run towards +Y.

use std::f64::consts::{PI, TAU};

use cad_values::Vec3;

use crate::det;
use crate::vec_geom::Vec3Geom;

/// The most rows [`LatLong`] takes.
pub const MAX_ROWS: u32 = 16384;

/// A latitude-longitude map of the whole sphere, twice as wide as it is high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LatLong {
    rows: u32,
}

impl LatLong {
    /// A map of `rows` rows, from 1 to [`MAX_ROWS`].
    #[must_use]
    pub fn new(rows: u32) -> Option<Self> {
        (1..=MAX_ROWS).contains(&rows).then_some(Self { rows })
    }

    /// How many rows it has.
    #[must_use]
    pub fn rows(self) -> u32 {
        self.rows
    }

    /// How many columns it has, twice its rows.
    #[must_use]
    pub fn columns(self) -> u32 {
        self.rows * 2
    }

    /// The angle a row spans, which is a column's angle at the equator too.
    #[must_use]
    pub fn step(self) -> f64 {
        PI / f64::from(self.rows)
    }

    /// The unit direction of a point in a texel: `across` from its first to its last longitude and
    /// `down` from its upper to its lower edge, both from 0 to 1. Equal parts of `down` are equal
    /// parts of the texel's solid angle.
    #[must_use]
    pub fn direction(self, [column, row]: [u32; 2], [across, down]: [f64; 2]) -> Vec3 {
        let (top, bottom) = band(row, self.rows);
        let z = (top * (1.0 - down) + bottom * down).clamp(-1.0, 1.0);
        let (sin, cos) =
            det::sin_cos(TAU * (f64::from(column) + across) / f64::from(self.columns()));
        let around = det::sqrt(((1.0 - z) * (1.0 + z)).max(0.0));
        Vec3::new(around * cos, around * sin, z)
    }

    /// The solid angle of each texel of `row`, in steradians.
    #[must_use]
    pub fn solid_angle(self, row: u32) -> f64 {
        // cos a - cos b as a product: the plain difference loses its digits at the poles.
        let middle = PI * (f64::from(row) + 0.5) / f64::from(self.rows);
        2.0 * self.step() * det::sin(middle) * det::sin(0.5 * self.step())
    }

    /// An angle no point of a texel is further than from its middle, [`Self::direction`] at
    /// `[0.5, 0.5]`: up to 1/√2 of a row along the meridian (in the rows at the poles) and half a
    /// column along the parallel.
    #[must_use]
    pub fn reach(self) -> f64 {
        1.25 * self.step()
    }
}

/// The heights of the upper and lower edge of `row`, one of `rows`, on the unit sphere.
fn band(row: u32, rows: u32) -> (f64, f64) {
    let edge = |row: f64| det::cos(PI * (row / f64::from(rows)));
    (edge(f64::from(row)), edge(f64::from(row) + 1.0))
}

/// Which rows of a map of `from` rows cover `row` of a map of `rows` rows, each with its share of
/// that row's solid angle. The shares add up to 1, so a map taken over with them keeps its energy.
#[must_use]
pub fn band_shares(row: u32, rows: u32, from: u32) -> Vec<(u32, f64)> {
    if row >= rows || from == 0 {
        return Vec::new();
    }
    let (top, bottom) = band(row, rows);
    let first = u64::from(row) * u64::from(from) / u64::from(rows);
    let end = ((u64::from(row) + 1) * u64::from(from)).div_ceil(u64::from(rows));
    let shares = (first..end.min(u64::from(from)))
        .filter_map(|index| u32::try_from(index).ok())
        .map(|index| {
            let (high, low) = band(index, from);
            (index, (high.min(top) - low.max(bottom)).max(0.0))
        })
        .collect();
    whole(shares)
}

/// Which columns of a map of `from` columns cover `column` of a map of `columns` columns, when the
/// first map is turned by `turn` radians about +Z, from +X towards +Y. The shares add up to 1.
#[must_use]
pub fn turn_shares(column: u32, columns: u32, from: u32, turn: f64) -> Vec<(u32, f64)> {
    if column >= columns || from == 0 || !turn.is_finite() {
        return Vec::new();
    }
    let start =
        (f64::from(column) / f64::from(columns) - turn / TAU).rem_euclid(1.0) * f64::from(from);
    let end = start + f64::from(from) / f64::from(columns);
    let mut shares = Vec::new();
    let mut at = start.floor();
    while at < end {
        let share = (at + 1.0).min(end) - at.max(start);
        // `at` is a whole number below 2 · `from`, so the cast is exact.
        shares.push(((at as u64 % u64::from(from)) as u32, share.max(0.0)));
        at += 1.0;
    }
    whole(shares)
}

/// `shares`, scaled so that they add up to 1.
fn whole(mut shares: Vec<(u32, f64)>) -> Vec<(u32, f64)> {
    let sum: f64 = shares.iter().map(|(_, share)| share).sum();
    if sum > 0.0 {
        for (_, share) in &mut shares {
            *share /= sum;
        }
    }
    shares
}

/// `count` points spread evenly over the unit square, whose projections on each side are `count`
/// separate values too: a thin shape along a side is met as well as one across it.
pub fn spread_points(count: u32) -> impl Iterator<Item = [f64; 2]> {
    // The golden ratio's fraction: its multiples stay spread for every count.
    const GOLDEN: f64 = 0.618_033_988_749_894_9;
    (0..count).map(move |i| {
        let i = f64::from(i) + 0.5;
        [i / f64::from(count), (i * GOLDEN).fract()]
    })
}

/// The unit direction from `from` to `to`, and how far it is; `None` at no distance.
#[must_use]
pub fn towards(from: Vec3, to: Vec3) -> Option<(Vec3, f64)> {
    let delta = to - from;
    let distance = delta.length();
    (distance.is_finite() && distance > 0.0).then(|| (delta / distance, distance))
}

/// How much of a light with a soft-edged cone about the unit `axis` leaves it along the unit
/// `direction`: 1 up to the inner half-angle, 0 from the outer one on, and a smoothstep of the
/// cosine, flat at both ends, between them. `inner` and `outer` are the half-angles' cosines.
#[must_use]
pub fn cone_share(axis: Vec3, direction: Vec3, inner: f64, outer: f64) -> f64 {
    let t = ((axis.dot(direction) - outer) / (inner - outer)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How much of a texel a shape covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    /// Nothing of it.
    None,
    /// Some of it, or too close to tell.
    Part,
    /// The whole of it.
    All,
}

/// A round disc on the sphere.
#[derive(Clone, Copy, Debug)]
pub struct SeenDisc {
    axis: Vec3,
    radius: f64,
    cos: f64,
}

impl SeenDisc {
    /// The disc of angular `radius` about `axis`, which need not be of unit length. `None` without a
    /// direction, or with a radius outside 0 to π.
    #[must_use]
    pub fn new(axis: Vec3, radius: f64) -> Option<Self> {
        let (axis, _) = towards(Vec3::ZERO, axis)?;
        (radius > 0.0 && radius <= PI).then(|| Self {
            axis,
            radius,
            cos: det::cos(radius),
        })
    }

    /// The unit direction of its middle.
    #[must_use]
    pub fn axis(self) -> Vec3 {
        self.axis
    }

    /// Its solid angle, in steradians.
    #[must_use]
    pub fn solid_angle(self) -> f64 {
        let half = det::sin(0.5 * self.radius);
        4.0 * PI * half * half
    }

    /// Whether the unit `direction` is in the disc.
    #[must_use]
    pub fn holds(self, direction: Vec3) -> bool {
        self.axis.dot(direction) >= self.cos
    }

    /// The cosine between the disc's middle and the unit `direction`.
    #[must_use]
    pub fn cosine(self, direction: Vec3) -> f64 {
        self.axis.dot(direction)
    }

    /// The rows of `map` it can reach; all others miss it.
    #[must_use]
    pub fn rows(self, map: LatLong) -> std::ops::Range<u32> {
        let middle = det::acos(self.axis.z.clamp(-1.0, 1.0));
        // A row of room on each side, for what the angle and the division round. The casts saturate.
        let first = ((middle - self.radius) / map.step() - 1.0) as u32;
        let end = ((middle + self.radius) / map.step() + 2.0) as u32;
        first..end.min(map.rows())
    }

    /// How much of everything within `reach` of the unit `direction` the disc covers.
    #[must_use]
    pub fn cover(self, direction: Vec3, reach: f64) -> Cover {
        let angle = det::atan2(
            self.axis.cross(direction).length(),
            self.axis.dot(direction),
        );
        if angle - reach > self.radius {
            Cover::None
        } else if angle + reach <= self.radius {
            Cover::All
        } else {
            Cover::Part
        }
    }
}

/// A flat rectangle as the origin sees it.
#[derive(Clone, Copy, Debug)]
pub struct SeenRectangle {
    centre: Vec3,
    half: [Vec3; 2],
    half_lengths: [f64; 2],
    normal: Vec3,
    to_plane: f64,
    /// The direction of its middle, and the cosine of the angle to its farthest corner: all of it is
    /// seen within that. -1 where that angle is no bound, from a right angle on.
    cap: (Vec3, f64),
}

impl SeenRectangle {
    /// The rectangle about `centre` with the perpendicular half-edges `u` and `v`, all relative to
    /// the point it is seen from. `None` when an edge has no length.
    #[must_use]
    pub fn new(centre: Vec3, u: Vec3, v: Vec3) -> Option<Self> {
        let (along_u, u_length) = towards(Vec3::ZERO, u)?;
        let (along_v, v_length) = towards(Vec3::ZERO, v)?;
        let (normal, _) = towards(Vec3::ZERO, along_u.cross(along_v))?;
        let to_plane = centre.dot(normal);
        let middle = towards(Vec3::ZERO, centre).map_or(Vec3::ZERO, |(direction, _)| direction);
        let nearest = [u + v, u - v, v - u, -u - v]
            .into_iter()
            .map(|corner| {
                towards(Vec3::ZERO, centre + corner)
                    .map_or(-1.0, |(direction, _)| direction.dot(middle))
            })
            .fold(1.0, f64::min);
        to_plane.is_finite().then_some(Self {
            cap: (middle, if nearest > 0.0 { nearest } else { -1.0 }),
            centre,
            half: [along_u, along_v],
            half_lengths: [u_length, v_length],
            normal,
            to_plane,
        })
    }

    /// Whether the side u × v points from is turned towards the viewpoint.
    #[must_use]
    pub fn faces_viewpoint(&self) -> bool {
        self.to_plane < 0.0
    }

    /// Whether the viewpoint is on the rectangle itself, where no direction shows it.
    #[must_use]
    pub fn holds_viewpoint(&self) -> bool {
        self.to_plane == 0.0
            && self
                .beside(-self.centre)
                .into_iter()
                .all(|past| past <= 0.0)
    }

    /// How far `offset`, a point of the plane from the rectangle's middle, is past each pair of
    /// sides; negative between them.
    fn beside(&self, offset: Vec3) -> [f64; 2] {
        let [u, v] = self.half;
        let [u_length, v_length] = self.half_lengths;
        [
            offset.dot(u).abs() - u_length,
            offset.dot(v).abs() - v_length,
        ]
    }

    /// How far off the rectangle is along the unit `direction`, when it is met there.
    fn distance(&self, direction: Vec3) -> Option<f64> {
        let distance = self.to_plane / direction.dot(self.normal);
        (distance.is_finite()
            && distance > 0.0
            && self
                .beside(direction * distance - self.centre)
                .into_iter()
                .all(|past| past <= 0.0))
        .then_some(distance)
    }

    /// How much of everything within `reach` of the unit `direction` the rectangle covers, for a
    /// reach of at most a few degrees: [`Cover::Part`] when it is too close to tell.
    #[must_use]
    pub fn cover(&self, direction: Vec3, reach: f64) -> Cover {
        if self.to_plane == 0.0 {
            return Cover::None;
        }
        // A cosine changes by less than the angle does.
        let (middle, farthest) = self.cap;
        if farthest > 0.0 && direction.dot(middle) < farthest - reach {
            return Cover::None;
        }
        let cosine = direction.dot(self.normal);
        if cosine.abs() <= 4.0 * reach {
            return Cover::Part;
        }
        let distance = self.to_plane / cosine;
        if distance <= 0.0 {
            return Cover::None;
        }
        // A turn by `reach` moves the point met by distance · tan(reach) / cos² at most where the
        // plane is seen steeply, and with reach below a quarter of the cosine by less than twice this.
        let slack = 2.0 * distance * reach / cosine.abs();
        let past = self.beside(direction * distance - self.centre);
        if past.into_iter().any(|past| past > slack) {
            Cover::None
        } else if past.into_iter().all(|past| past < -slack) {
            Cover::All
        } else {
            Cover::Part
        }
    }

    /// Its solid angle, in steradians; 0 seen edge-on.
    #[must_use]
    pub fn solid_angle(&self) -> f64 {
        if self.to_plane == 0.0 {
            return 0.0;
        }
        let [u, v] = self.half;
        let [u_length, v_length] = self.half_lengths;
        let corner = |a: f64, b: f64| self.centre + u * (a * u_length) + v * (b * v_length);
        let [a, b, c, d] = [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ];
        [[a, b, c], [a, c, d]]
            .into_iter()
            .map(|triangle| {
                let (over, under) = solid_angle_terms(triangle);
                2.0 * det::atan2(over, under).abs()
            })
            .sum()
    }
}

/// Which of `rectangles` is seen along the unit `direction`, by its place: the nearest one that is
/// met there, the first of two equally near.
#[must_use]
pub fn seen_first<'a>(
    rectangles: impl IntoIterator<Item = &'a SeenRectangle>,
    direction: Vec3,
) -> Option<usize> {
    rectangles
        .into_iter()
        .enumerate()
        .filter_map(|(place, rectangle)| Some((place, rectangle.distance(direction)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(place, _)| place)
}

/// Whether one of `rectangles` is in front of a point `far` off along the unit `direction`.
#[must_use]
pub fn hidden<'a>(
    rectangles: impl IntoIterator<Item = &'a SeenRectangle>,
    direction: Vec3,
    far: f64,
) -> bool {
    rectangles
        .into_iter()
        .any(|rectangle| rectangle.distance(direction).is_some_and(|d| d < far))
}

/// The two terms of the van Oosterom and Strackee formula ("The Solid Angle of a Plane Triangle",
/// IEEE TBME 1983) for the triangle `a b c` given relative to the point it is seen from:
/// `(over, under)`, with the solid angle `2 atan2(over, under)`. `over` is the triple product,
/// whose sign says which side of the triangle's plane the point lies on.
#[must_use]
pub fn solid_angle_terms([a, b, c]: [Vec3; 3]) -> (f64, f64) {
    let (la, lb, lc) = (a.length(), b.length(), c.length());
    let over = a.dot(b.cross(c));
    let under = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
    (over, under)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texels_cover_the_sphere_once_and_start_at_x() {
        for rows in [1, 2, 7, 512] {
            let map = LatLong::new(rows).unwrap();
            let sum: f64 = (0..rows)
                .map(|row| map.solid_angle(row) * f64::from(map.columns()))
                .sum();
            assert!((sum - 4.0 * PI).abs() < 1e-12, "{rows}: {sum}");
        }
        assert!(LatLong::new(0).is_none() && LatLong::new(MAX_ROWS + 1).is_none());
        let map = LatLong::new(2).unwrap();
        // The lower edge of the upper row is the equator: four columns, a quarter turn each.
        for (column, [x, y]) in [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]]
            .into_iter()
            .enumerate()
        {
            let d = map.direction([column as u32, 0], [0.0, 1.0]);
            assert!(
                (d - Vec3::new(x, y, 0.0)).length() < 1e-15,
                "{column}: {d:?}"
            );
        }
        assert_eq!(map.direction([0, 0], [0.3, 0.0]), Vec3::new(0.0, 0.0, 1.0));
        assert!((map.direction([3, 1], [0.3, 1.0]) - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-15);
        // No point of a texel is out of its reach, at the poles and at the equator.
        let map = LatLong::new(16).unwrap();
        for row in 0..16 {
            let middle = map.direction([5, row], [0.5, 0.5]);
            for corner in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]] {
                let d = map.direction([5, row], corner);
                assert!(
                    det::atan2(middle.cross(d).length(), middle.dot(d)) < map.reach(),
                    "{row}"
                );
            }
        }
    }

    #[test]
    fn shares_keep_the_energy_of_another_size_and_turn() {
        // The same size without a turn, and half the size: whole texels.
        assert_eq!(band_shares(3, 8, 8), [(3, 1.0)]);
        let pair = band_shares(1, 4, 8);
        assert_eq!(pair.iter().map(|(row, _)| *row).collect::<Vec<_>>(), [2, 3]);
        // From 45° to 90°, the row above 67.5° holds cos 45° - cos 67.5° of cos 45°.
        assert!(
            (pair[0].1 - (1.0 - 0.382_683_432_365_089_8 / std::f64::consts::FRAC_1_SQRT_2)).abs()
                < 1e-15
        );
        // A quarter turn towards +Y: what was at +X is a quarter of the columns on.
        let quarter = turn_shares(2, 8, 8, TAU / 4.0);
        assert!(
            quarter
                .iter()
                .all(|(column, share)| *share < 1e-12 || (*column == 0 && *share > 1.0 - 1e-12)),
            "{quarter:?}"
        );
        // Across the seam: half a column back is half of the last and half of the first.
        let seam = turn_shares(0, 8, 8, TAU / 16.0);
        assert!(
            seam.len() == 2 && seam[0].0 == 7 && seam[1].0 == 0 && (seam[0].1 - 0.5).abs() < 1e-12,
            "{seam:?}"
        );
        // Every source texel is handed out once, whatever the sizes and the turn.
        for (to, from, turn) in [(12, 20, 0.7), (20, 12, -3.1), (16, 16, 1e5)] {
            let (mut columns, mut rows) = (vec![0.0; from as usize], vec![0.0; from as usize]);
            let map = LatLong::new(to).unwrap();
            let source = LatLong::new(from).unwrap();
            for at in 0..to {
                for (index, share) in turn_shares(at, to, from, turn) {
                    columns[index as usize] += share * f64::from(from) / f64::from(to);
                }
                for (index, share) in band_shares(at, to, from) {
                    rows[index as usize] += share * map.solid_angle(at) * f64::from(to)
                        / (source.solid_angle(index) * f64::from(from));
                }
            }
            assert!(
                columns.iter().chain(&rows).all(|v| (v - 1.0).abs() < 1e-9),
                "{to} {from}: {columns:?} {rows:?}"
            );
        }
        assert!(band_shares(4, 4, 8).is_empty() && band_shares(0, 4, 0).is_empty());
        assert!(turn_shares(0, 4, 8, f64::NAN).is_empty() && turn_shares(4, 4, 8, 0.0).is_empty());
    }

    #[test]
    fn a_cube_face_is_a_sixth_of_the_sphere_from_its_middle() {
        let face = SeenRectangle::new(
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(0.0, 2.0, 0.0),
        )
        .unwrap();
        assert!((face.solid_angle() - 4.0 * PI / 6.0).abs() < 1e-14);
        assert!(
            !face.faces_viewpoint(),
            "u x v points on from the viewpoint"
        );
        assert_eq!(face.distance(Vec3::new(0.0, 0.0, 1.0)), Some(2.0));
        assert_eq!(face.distance(Vec3::new(0.0, 0.0, -1.0)), None);
        assert_eq!(face.distance(Vec3::new(1.0, 0.0, 0.0)), None);
        // Its corner is 54.7356° off the axis, its side 45°.
        let at = |degrees: f64| {
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            Vec3::new(sin, 0.0, cos)
        };
        assert!(face.distance(at(44.9)).is_some() && face.distance(at(45.1)).is_none());
        assert_eq!(
            [30.0, 45.0, 60.0, 90.0, 120.0].map(|a| face.cover(at(a), 0.02)),
            [
                Cover::All,
                Cover::Part,
                Cover::None,
                Cover::None,
                Cover::None
            ]
        );
        // A panel that reaches nearly to the horizon can't be told from its edge there, but is not
        // behind the viewpoint.
        let wide = SeenRectangle::new(
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::new(400.0, 0.0, 0.0),
            Vec3::new(0.0, 2.0, 0.0),
        )
        .unwrap();
        assert_eq!(
            [60.0, 89.0, 120.0].map(|a| wide.cover(at(a), 0.02)),
            [Cover::All, Cover::Part, Cover::None]
        );
        // Edge-on it covers nothing, and a viewpoint on it is told apart from one beside it.
        for (x, on) in [(1.0, true), (5.0, false)] {
            let flat = SeenRectangle::new(
                Vec3::new(x, 0.0, 0.0),
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(0.0, 2.0, 0.0),
            )
            .unwrap();
            assert_eq!((flat.holds_viewpoint(), flat.solid_angle()), (on, 0.0));
            assert_eq!(flat.cover(Vec3::new(1.0, 0.0, 0.0), 0.02), Cover::None);
        }
        assert!(SeenRectangle::new(Vec3::ZERO, Vec3::ZERO, Vec3::new(0.0, 2.0, 0.0)).is_none());
    }

    #[test]
    fn discs_and_cones_follow_their_angles() {
        let disc = SeenDisc::new(Vec3::new(0.0, 0.0, 7.0), PI / 3.0).unwrap();
        // 2π (1 - cos 60°) = π.
        assert!((disc.solid_angle() - PI).abs() < 1e-14);
        assert!(disc.holds(Vec3::new(0.0, 0.0, 1.0)) && !disc.holds(Vec3::new(1.0, 0.0, 0.0)));
        assert_eq!(disc.cover(Vec3::new(1.0, 0.0, 0.0), 0.1), Cover::None);
        assert_eq!(disc.cover(Vec3::new(0.0, 0.0, 1.0), 0.1), Cover::All);
        assert_eq!(disc.cover(Vec3::new(0.0, 0.0, 1.0), 1.1), Cover::Part);
        assert!(
            SeenDisc::new(Vec3::ZERO, 1.0).is_none()
                && SeenDisc::new(Vec3::new(0.0, 0.0, 1.0), 0.0).is_none()
        );
        // A cone from cos 1 to cos 0: half way in the cosine, half of the light.
        let z = Vec3::new(0.0, 0.0, 1.0);
        let half = Vec3::new(det::sqrt(0.75), 0.0, 0.5);
        assert!((cone_share(z, half, 1.0, 0.0) - 0.5).abs() < 1e-15);
        assert_eq!(
            (cone_share(z, z, 1.0, 0.0), cone_share(z, -z, 1.0, 0.0)),
            (1.0, 0.0)
        );
        assert_eq!(towards(z, z), None);
        assert_eq!(towards(z, Vec3::new(0.0, 0.0, -3.0)), Some((-z, 4.0)));
    }

    #[test]
    fn spread_points_meet_a_thin_strip_either_way() {
        let points: Vec<[f64; 2]> = spread_points(1024).collect();
        assert!(points.iter().flatten().all(|v| (0.0..1.0).contains(v)));
        // A strip 1/64 wide holds 16 of 1024 points, across and along.
        for side in 0..2 {
            for start in [0.0, 0.3, 0.62, 0.95] {
                let met = points
                    .iter()
                    .filter(|p| (start..start + 1.0 / 64.0).contains(&p[side]))
                    .count();
                assert!((14..=18).contains(&met), "{side} {start}: {met}");
            }
        }
    }

    #[test]
    fn the_nearest_rectangle_is_seen_and_hides_what_is_behind_it() {
        let at = |x: f64, half: f64| {
            SeenRectangle::new(
                Vec3::new(x, 0.0, 0.0),
                Vec3::new(0.0, half, 0.0),
                Vec3::new(0.0, 0.0, half),
            )
            .unwrap()
        };
        let panels = [at(20.0, 10.0), at(10.0, 1.0), at(10.0, 1.0), at(-5.0, 1.0)];
        let x = Vec3::new(1.0, 0.0, 0.0);
        // Straight on the near one, the first of the two alike; past its edge the far one.
        assert_eq!(seen_first(&panels, x), Some(1));
        let (sin, cos) = det::sin_cos(0.2);
        assert_eq!(seen_first(&panels, Vec3::new(cos, sin, 0.0)), Some(0));
        assert_eq!(seen_first(&panels, Vec3::new(0.0, 0.0, 1.0)), None);
        assert!(hidden(&panels, x, 10.5) && !hidden(&panels, x, 9.5));
        assert!(!hidden(&panels[..1], x, 15.0));
    }
}
