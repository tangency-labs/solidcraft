//! Projective maps of the plane (homographies): how a camera without lens distortion sees a flat
//! thing. Four points and where they go fix one, so a photo with a known rectangle in it can be
//! laid flat again. After P. Heckbert, *Fundamentals of Texture Mapping and Image Warping* (1989),
//! section 2.2.3: the unit square onto each four-sided shape, one after the inverse of the other.

use cad_values::Vec2;

use crate::Aabb2;
use crate::prelude::*;

/// Row-major, for the column `[x, y, 1]`.
type Matrix3 = [[f64; 3]; 3];

/// A projective map of the plane: `(x, y)` goes to `(u, v) / w` with `[u, v, w] = m [x, y, 1]`.
///
/// `w` is the point's [`weight`](Self::weight), 1 in the middle of the shape the map was made
/// from. Seen as a photo, it is how many times nearer to the camera than that middle the point
/// lies. It falls to 0 at the horizon, and what is beyond has no image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projective2 {
    m: Matrix3,
}

/// The sine of a corner's angle up to which the corner counts as straight ([`quad_turn`]).
const STRAIGHT_SIN: f64 = 1e-6;

/// Which way round the corners of a four-sided shape go: 1 for counter-clockwise with y up (which
/// is clockwise on a screen, with y down), -1 for the other way. `None` when its sides cross, a
/// corner dents inward or is straight, two corners are the same, or a number is not finite.
#[must_use]
pub fn quad_turn(corners: [Vec2; 4]) -> Option<f64> {
    let [a, b, c, d] = corners;
    let sine = |p: Vec2, at: Vec2, q: Vec2| {
        let (before, after) = ((at - p).normalized()?, (q - at).normalized()?);
        Some(before.cross(after))
    };
    let sines = [
        sine(d, a, b)?,
        sine(a, b, c)?,
        sine(b, c, d)?,
        sine(c, d, a)?,
    ];
    if sines.iter().all(|s| *s > STRAIGHT_SIN) {
        Some(1.0)
    } else if sines.iter().all(|s| *s < -STRAIGHT_SIN) {
        Some(-1.0)
    } else {
        None
    }
}

fn product(a: &Matrix3, b: &Matrix3) -> Matrix3 {
    let [b0, b1, b2] = b;
    a.map(|[x, y, z]| {
        let mut row = [0.0; 3];
        for (((r, p), q), s) in row.iter_mut().zip(b0).zip(b1).zip(b2) {
            *r = x * p + y * q + z * s;
        }
        row
    })
}

/// The inverse times the determinant.
fn adjugate(&[[a, b, c], [d, e, f], [g, h, i]]: &Matrix3) -> Matrix3 {
    [
        [e * i - f * h, c * h - b * i, b * f - c * e],
        [f * g - d * i, a * i - c * g, c * d - a * f],
        [d * h - e * g, b * g - a * h, a * e - b * d],
    ]
}

/// The map of the unit square's corners (0,0), (1,0), (1,1), (0,1) onto `corners`, which make a
/// shape without a dent ([`quad_turn`]).
fn square_onto([p, q, r, s]: [Vec2; 4]) -> Matrix3 {
    let sum = (p - q) + (r - s);
    let (along, across) = (q - r, s - r);
    let area = along.cross(across);
    let (g, h) = (sum.cross(across) / area, along.cross(sum) / area);
    let (x, y) = ((q - p) + q * g, (s - p) + s * h);
    [[x.x, y.x, p.x], [x.y, y.y, p.y], [g, h, 1.0]]
}

/// `corners` moved and scaled to lie within 1 of the origin, where products of coordinates stay
/// of one size; with the middle and the size that take them back.
fn near_one(corners: [Vec2; 4]) -> ([Vec2; 4], Vec2, f64) {
    let mut around = Aabb2::EMPTY;
    for p in corners {
        around.add(p);
    }
    let (middle, half) = (around.center(), around.size() / 2.0);
    let size = half.x.max(half.y);
    (corners.map(|p| (p - middle) / size), middle, size)
}

impl Projective2 {
    /// The map that takes the corners `from` to the corners `to`, in their order. `None` unless
    /// both are shapes without a dent ([`quad_turn`]).
    #[must_use]
    pub fn between(from: [Vec2; 4], to: [Vec2; 4]) -> Option<Self> {
        quad_turn(from)?;
        quad_turn(to)?;
        let (from, at, size) = near_one(from);
        let (to, there, scale) = near_one(to);
        let unit = product(&square_onto(to), &adjugate(&square_onto(from)));
        let shrink = [
            [1.0 / size, 0.0, -at.x / size],
            [0.0, 1.0 / size, -at.y / size],
            [0.0, 0.0, 1.0],
        ];
        let grow = [
            [scale, 0.0, there.x],
            [0.0, scale, there.y],
            [0.0, 0.0, 1.0],
        ];
        let map = Self {
            m: product(&grow, &product(&unit, &shrink)),
        };
        let middle = from.into_iter().fold(Vec2::ZERO, |sum, p| sum + p) / 4.0;
        map.scaled(1.0 / map.weight(at + middle * size))
    }

    /// The same map with its matrix times `by`; `None` when a number of it is not finite.
    fn scaled(self, by: f64) -> Option<Self> {
        let m = self.m.map(|row| row.map(|x| x * by));
        m.iter()
            .flatten()
            .all(|x| x.is_finite())
            .then_some(Self { m })
    }

    /// The map back. `None` when a number of it is not finite.
    #[must_use]
    pub fn inverse(&self) -> Option<Self> {
        let back = adjugate(&self.m);
        let [[a, b, c], ..] = self.m;
        let [[x, ..], [y, ..], [z, ..]] = back;
        Self { m: back }.scaled(1.0 / (a * x + b * y + c * z))
    }

    /// Its matrix by rows, for the column `[x, y, 1]`, times the factor that makes the last number
    /// 1. As it is when that number is 0: the origin then lies on the horizon.
    #[must_use]
    pub fn matrix(&self) -> [[f64; 3]; 3] {
        let [_, _, [.., last]] = self.m;
        self.scaled(1.0 / last).unwrap_or(*self).m
    }

    /// How many times nearer to the camera than the middle of the shape the map was made from the
    /// point `p` lies: 0 on the horizon, below 0 beyond it.
    #[must_use]
    pub fn weight(&self, p: Vec2) -> f64 {
        let [_, _, [g, h, i]] = self.m;
        g * p.x + h * p.y + i
    }

    /// Where `p` goes; `None` on the horizon and beyond it.
    #[must_use]
    pub fn apply(&self, p: Vec2) -> Option<Vec2> {
        let [[a, b, c], [d, e, f], _] = self.m;
        let w = self.weight(p);
        let q = Vec2::new((a * p.x + b * p.y + c) / w, (d * p.x + e * p.y + f) / w);
        (w > 0.0 && q.x.is_finite() && q.y.is_finite()).then_some(q)
    }

    /// Where a short step along x and one along y go at `p`, each per unit of its length.
    fn steps(&self, p: Vec2) -> Option<[Vec2; 2]> {
        let [[a, b, _], [d, e, _], [g, h, _]] = self.m;
        let (q, w) = (self.apply(p)?, self.weight(p));
        Some([(Vec2::new(a, d) - q * g) / w, (Vec2::new(b, e) - q * h) / w])
    }

    /// The most that the map lengthens a short segment at `p`, over all its directions.
    #[must_use]
    pub fn stretch(&self, p: Vec2) -> Option<f64> {
        let [x, y] = self.steps(p)?;
        // The larger singular value: the lengths of the turning and the mirroring part together.
        Some(((x - y.perp()).len() + (x + y.perp()).len()) / 2.0)
    }

    /// How far the image of `p` moves when `p` is off by `by.x` along x and by `by.y` along y,
    /// each to the side that moves it more, for steps small against the shape.
    #[must_use]
    pub fn error_at(&self, p: Vec2, by: Vec2) -> Option<f64> {
        let [x, y] = self.steps(p)?;
        let (x, y) = (x * by.x, y * by.y);
        Some((x + y).len().max((x - y).len()))
    }

    /// The box around the image of `area`, with what lies more than 1 / `least` times as far from
    /// the camera as the shape's middle ([`weight`](Self::weight) under `least`) left out; and
    /// whether any was. `None` when nothing is left or `least` is not above 0.
    #[must_use]
    pub fn image_box(&self, area: Aabb2, least: f64) -> Option<(Aabb2, bool)> {
        if least.is_nan() || least <= 0.0 {
            return None;
        }
        let (min, max) = (area.min, area.max);
        let corners = [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)];
        let mut around = Aabb2::EMPTY;
        let mut cut = false;
        for (i, p) in corners.into_iter().enumerate() {
            let q = corners.get(i + 1).copied().unwrap_or(min);
            let (here, next) = (self.weight(p), self.weight(q));
            if here >= least {
                around.add(self.apply(p)?);
            } else {
                cut = true;
            }
            if (here >= least) != (next >= least) {
                around.add(self.apply(p.lerp(q, (least - here) / (next - here)))?);
            }
        }
        let size = around.size();
        (size.x > 0.0 && size.y > 0.0 && size.x.is_finite() && size.y.is_finite())
            .then_some((around, cut))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The corners of a 40 × 24 mm plate in a photo taken at an angle, in pixels with y down, and
    /// on the plate, in millimetres (the numbers of #39296).
    const PHOTO: [Vec2; 4] = [
        Vec2::new(100.0, 340.0),
        Vec2::new(520.0, 310.0),
        Vec2::new(450.0, 110.0),
        Vec2::new(140.0, 90.0),
    ];
    const PLATE: [Vec2; 4] = [
        Vec2::new(0.0, 0.0),
        Vec2::new(40.0, 0.0),
        Vec2::new(40.0, 24.0),
        Vec2::new(0.0, 24.0),
    ];

    /// Where the lines `a`-`b` and `c`-`d` meet.
    fn meet(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> Vec2 {
        let t = (c - a).cross(d - c) / (b - a).cross(d - c);
        a.lerp(b, t)
    }

    #[test]
    fn four_corners_of_a_photo_land_on_the_plate_they_show() {
        let map = Projective2::between(PHOTO, PLATE).unwrap();
        for (p, q) in PHOTO.into_iter().zip(PLATE) {
            assert!(map.apply(p).unwrap().dist(q) < 1e-12, "{p:?}");
        }
        // A camera keeps lines straight, so the plate's middle is where its diagonals meet in the
        // photo. Its long sides run together there: a line from that point through the middle
        // halves the short sides.
        let [a, b, c, d] = PHOTO;
        let middle = meet(a, c, b, d);
        assert!(map.apply(middle).unwrap().dist(Vec2::new(20.0, 12.0)) < 1e-11);
        let far = meet(a, b, d, c);
        let left = meet(middle, far, a, d);
        assert!(map.apply(left).unwrap().dist(Vec2::new(0.0, 12.0)) < 1e-11);
        // The two points the issue gives, to the 1e-7 pixels it gives them to.
        for (p, q) in [
            ((247.315_026_7, 194.218_154_1), (12.0, 12.0)),
            ((320.985_401_5, 194.781_021_9), (20.0, 12.0)),
        ] {
            let q = Vec2::new(q.0, q.1);
            assert!(map.apply(Vec2::new(p.0, p.1)).unwrap().dist(q) < 1e-7);
        }
    }

    #[test]
    fn the_map_back_undoes_it() {
        let map = Projective2::between(PHOTO, PLATE).unwrap();
        let back = map.inverse().unwrap();
        let other = Projective2::between(PLATE, PHOTO).unwrap();
        for p in [(0.0, 0.0), (17.0, 3.0), (-5.0, 30.0), (60.0, -4.0)] {
            let p = Vec2::new(p.0, p.1);
            let q = back.apply(p).unwrap();
            assert!(map.apply(q).unwrap().dist(p) < 1e-10, "{p:?}");
            assert!(other.apply(p).unwrap().dist(q) < 1e-9, "{p:?}");
        }
        // The matrix is the map's up to a factor, and ends in 1.
        let m = map.matrix();
        assert!((m[2][2] - 1.0).abs() < 1e-15);
        let p = PHOTO[2];
        let row = |[x, y, z]: [f64; 3]| x * p.x + y * p.y + z;
        assert!((row(m[0]) / row(m[2]) - 40.0).abs() < 1e-11);
        assert!((row(m[1]) / row(m[2]) - 24.0).abs() < 1e-11);
    }

    /// A picture taken from straight above only changes its size, by one factor everywhere.
    #[test]
    fn a_straight_picture_is_only_scaled() {
        let photo = [(50.0, 170.0), (250.0, 170.0), (250.0, 50.0), (50.0, 50.0)];
        let photo = photo.map(|(x, y)| Vec2::new(x, y));
        let map = Projective2::between(photo, PLATE).unwrap();
        for p in [(0.0, 0.0), (400.0, 0.0), (311.0, 97.0)] {
            let p = Vec2::new(p.0, p.1);
            assert!((map.weight(p) - 1.0).abs() < 1e-15);
            assert!((map.stretch(p).unwrap() - 0.2).abs() < 1e-15);
            let want = Vec2::new((p.x - 50.0) / 5.0, (170.0 - p.y) / 5.0);
            assert!(map.apply(p).unwrap().dist(want) < 1e-12);
        }
        let all = Aabb2 {
            min: Vec2::ZERO,
            max: Vec2::new(400.0, 300.0),
        };
        let (around, cut) = map.image_box(all, 0.25).unwrap();
        assert!(!cut);
        assert!(around.min.dist(Vec2::new(-10.0, -26.0)) < 1e-12);
        assert!(around.max.dist(Vec2::new(70.0, 34.0)) < 1e-12);
    }

    /// The stretch and the picking error against steps of a millionth of a pixel.
    #[test]
    fn stretch_and_picking_error_are_those_of_small_steps() {
        let map = Projective2::between(PHOTO, PLATE).unwrap();
        for p in PHOTO {
            let at = map.apply(p).unwrap();
            let moved = |x: f64, y: f64| {
                let step = 1e-6;
                map.apply(p + Vec2::new(x, y) * step).unwrap().dist(at) / step
            };
            let most = (0..3600)
                .map(|i| Vec2::from_angle(f64::from(i) * std::f64::consts::TAU / 3600.0))
                .map(|d| moved(d.x, d.y))
                .fold(0.0, f64::max);
            assert!((map.stretch(p).unwrap() - most).abs() < 1e-6, "{p:?}");
            let off = moved(0.5, 0.5).max(moved(0.5, -0.5));
            let error = map.error_at(p, Vec2::new(0.5, 0.5)).unwrap();
            assert!((error - off).abs() < 1e-6, "{p:?} {error} {off}");
        }
    }

    /// Sides that run together meet at the horizon: what is near it or beyond is left out.
    #[test]
    fn nothing_is_shown_beyond_the_horizon() {
        // A 10 mm square on the ground: 100 pixels wide in front, 50 behind, 50 pixels high.
        let photo = [
            (100.0, 200.0),
            (200.0, 200.0),
            (175.0, 150.0),
            (125.0, 150.0),
        ];
        let photo = photo.map(|(x, y)| Vec2::new(x, y));
        let square = PLATE.map(|p| Vec2::new(p.x / 4.0, p.y / 2.4));
        let map = Projective2::between(photo, square).unwrap();
        // The sides meet at (150, 100), so that row is the horizon.
        let there = |x: f64, y: f64| map.apply(Vec2::new(x, y));
        assert!(map.weight(Vec2::new(30.0, 100.0)).abs() < 1e-12);
        assert_eq!(there(150.0, 99.0), None);
        assert!(there(150.0, 101.0).unwrap().y > 100.0);
        let all = Aabb2 {
            min: Vec2::ZERO,
            max: Vec2::new(300.0, 200.0),
        };
        // The middle of the corners is at y = 175, weight 1, 75 pixels below the horizon: a fifth
        // of that is y = 115. The distance runs as 1 / (y - 100): 0 mm at 200, 10 mm at 150, so
        // 10 (100 / (y - 100) - 1) mm.
        let (around, cut) = map.image_box(all, 0.2).unwrap();
        assert!(cut);
        assert!(around.min.y.abs() < 1e-11);
        assert!((around.max.y - 10.0 * (100.0 / 15.0 - 1.0)).abs() < 1e-9);
        assert_eq!(map.image_box(all, 0.0), None);
        assert_eq!(map.image_box(all, f64::NAN), None);
        let beyond = Aabb2 {
            min: Vec2::ZERO,
            max: Vec2::new(300.0, 90.0),
        };
        assert_eq!(map.image_box(beyond, 0.2), None);
    }

    #[test]
    fn shapes_with_a_dent_have_no_map() {
        let at = |p: [(f64, f64); 4]| p.map(|(x, y)| Vec2::new(x, y));
        assert_eq!(quad_turn(PLATE), Some(1.0));
        let [a, b, c, d] = PLATE;
        assert_eq!(quad_turn([d, c, b, a]), Some(-1.0));
        for bad in [
            [a, c, b, d],
            [a, b, b, d],
            [a, a, a, a],
            at([(0.0, 0.0), (40.0, 0.0), (5.0, 5.0), (0.0, 24.0)]),
            at([(0.0, 0.0), (20.0, 0.0), (40.0, 0.0), (0.0, 24.0)]),
            at([(0.0, 0.0), (f64::NAN, 0.0), (40.0, 24.0), (0.0, 24.0)]),
            at([(0.0, 0.0), (f64::INFINITY, 0.0), (40.0, 24.0), (0.0, 24.0)]),
        ] {
            assert_eq!(quad_turn(bad), None, "{bad:?}");
            assert_eq!(Projective2::between(bad, PLATE), None, "{bad:?}");
            assert_eq!(Projective2::between(PLATE, bad), None, "{bad:?}");
        }
        // Numbers far too large or small give no map or one of finite numbers, never a panic.
        for size in [1e-300, 1e-160, 1e160, 1e300, f64::MAX] {
            let huge = PLATE.map(|p| p * (size / 40.0));
            for map in [
                Projective2::between(huge, PLATE),
                Projective2::between(PLATE, huge),
            ]
            .into_iter()
            .flatten()
            {
                assert!(map.matrix().iter().flatten().all(|x| x.is_finite()));
                let _ = (map.inverse(), map.stretch(b), map.apply(huge[2]));
            }
        }
    }
}
