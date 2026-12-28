//! The section of a closed strip that runs round a corner between two bodies: the outlines it is
//! split in, in layers and side by side, and what a sloped or a rounded end of a stretch of it is cut with.

use cad_values::Vec3;

use crate::det::DetMath;
use crate::vec_geom::Vec3Geom;

/// How far an outline laps over its own share of the section.
const LAP: f64 = 1.05;
/// How far an outline at a side is open past it, over the section's width, and over its height.
const PAST_SIDE: f64 = 0.25;
const PAST_FACE: f64 = 0.5;
/// How near the parting line a click lies on neither half (mm).
const ON_LINE: f64 = 1e-3;
/// How far a rounded end's ellipsoid clears the whole section where the end begins.
const CLEAR: f64 = 0.01;

/// The way out of one half of a ring about `at`, `up` its axis, parted along `along` (both unit, square to each other): of the
/// half the first of `clicks` off that line lies over (of the one to its left with none), or with `other` of the other half.
#[must_use]
pub fn way_out_of_half(
    at: Vec3,
    up: Vec3,
    along: Vec3,
    clicks: impl IntoIterator<Item = Vec3>,
    other: bool,
) -> Vec3 {
    let left = up.cross(along);
    let clicked = clicks
        .into_iter()
        .map(|p| (p - at).dot(left))
        .find(|off| off.abs() > ON_LINE)
        .unwrap_or(1.0);
    if (clicked > 0.0) == other {
        left
    } else {
        left * -1.0
    }
}

/// How long the chain `points` is on the half that `out` points out of at `at`, each step where its middle is.
#[must_use]
pub fn length_in_half(points: &[Vec3], at: Vec3, out: Vec3) -> f64 {
    let step = |pair: &[Vec3]| match *pair {
        [a, b] if ((a + b) * 0.5 - at).dot(out) < 0.0 => a.dist(b),
        _ => 0.0,
    };
    points.windows(2).map(step).sum()
}

/// The section at one place round the corner.
#[derive(Clone, Copy, Debug)]
pub struct RingSection {
    /// The two edges of its face.
    pub toes: [Vec3; 2],
    /// The corner it lies in.
    pub corner: Vec3,
    /// The unit way out of its face, square to the line between the toes.
    pub out: Vec3,
    /// How high its face stands over that line.
    pub bow: f64,
}

/// One of the parts a section is split in.
#[derive(Clone, Copy, Debug)]
pub struct PassPlace {
    /// Its layer, from the corner (from the second toe with `upright`), of how many.
    pub layer: usize,
    /// How many layers there are.
    pub layers: usize,
    /// Its place in the layer, from the first toe (from the corner), of how many.
    pub at: u32,
    /// How many parts the layer has.
    pub of: u32,
    /// Whether the layers stand side by side from toe to toe.
    pub upright: bool,
}

impl PassPlace {
    /// The corners of its outline.
    pub const CORNERS: usize = 8;
}

impl RingSection {
    /// The unit way from toe to toe, how far that is, where along it the corner lies, and how deep.
    fn read(&self) -> Option<(Vec3, f64, f64, f64)> {
        let [a, b] = self.toes;
        let (across, wide) = ((b - a).normalized()?, a.dist(b));
        let (foot, deep) = (
            (self.corner - a).dot(across),
            (a - self.corner).dot(self.out),
        );
        (deep > 0.0 && foot > 0.0 && foot < wide).then_some((across, wide, foot, deep))
    }

    /// How high it stands over its corner.
    #[must_use]
    pub fn high(&self) -> Option<f64> {
        self.read().map(|(.., deep)| deep + self.bow)
    }

    /// How far its farther toe lies from its corner.
    #[must_use]
    pub fn reach(&self) -> f64 {
        self.corner
            .dist(self.toes[0])
            .max(self.corner.dist(self.toes[1]))
    }

    /// The outline of the part at `place`: eight points of an ellipse over its share of the section, from
    /// the first toe's side out over the face to the second's; at the section's own sides open past them,
    /// `spare` more at the toes. `None` where the corner does not lie under the face.
    #[must_use]
    pub fn pass(&self, place: &PassPlace, spare: f64) -> Option<[Vec3; PassPlace::CORNERS]> {
        let (across, wide, foot, deep) = self.read()?;
        let layers = place.layers as f64;
        let (first, last) = (place.layer == 0, place.layer + 1 == place.layers);
        let (begin, end) = (place.at == 0, place.at + 1 == place.of);
        // its share: from and to along the face, and up from the corner (the face's line is 0)
        let ([x0, x1], [y0, y1], [left, right, low, high]) = if place.upright {
            let step = wide / layers;
            let x1 = wide - place.layer as f64 * step;
            let x0 = x1 - step;
            let under = |x: f64| {
                deep * if x < foot {
                    x / foot
                } else {
                    (wide - x) / (wide - foot)
                }
            };
            let most = if (x0..=x1).contains(&foot) {
                deep
            } else {
                under(x0).max(under(x1))
            };
            let each = (most + self.bow) / f64::from(place.of);
            let y0 = f64::from(place.at) * each - most;
            ([x0, x1], [y0, y0 + each], [last, first, begin, end])
        } else {
            let step = (deep + self.bow) / layers;
            let y0 = place.layer as f64 * step - deep;
            let share = ((y0 + step + deep) / deep).min(1.0);
            let each = wide * share / f64::from(place.of);
            let x0 = foot * (1.0 - share) + f64::from(place.at) * each;
            ([x0, x0 + each], [y0, y0 + step], [begin, end, first, last])
        };
        let (cx, cy) = (0.5 * (x0 + x1), 0.5 * (y0 + y1));
        let (hx, hy) = (LAP * 0.5 * (x1 - x0), LAP * 0.5 * (y1 - y0));
        let (side, up) = (PAST_SIDE * wide + spare, PAST_FACE * (deep + self.bow));
        // (the corner itself is no way past: from there on the bead closes in on the other side)
        let down = PAST_FACE * deep;
        // the ellipse through the four corners of its share
        let long = std::f64::consts::SQRT_2;
        let place_of = |[x, y]: [f64; 2]| {
            let open = |to: f64, less: Option<f64>, more: Option<f64>| {
                if to < 0.0 {
                    -less.unwrap_or(0.0)
                } else if to > 0.0 {
                    more.unwrap_or(0.0)
                } else {
                    0.0
                }
            };
            let along = cx + hx * x + open(x, left.then_some(side), right.then_some(side));
            let over = cy + hy * y + open(y, low.then_some(down), high.then_some(up));
            self.toes[0] + across * along + self.out * over
        };
        let ring = [
            [-1.0, -1.0],
            [-long, 0.0],
            [-1.0, 1.0],
            [0.0, long],
            [1.0, 1.0],
            [long, 0.0],
            [1.0, -1.0],
            [0.0, -long],
        ];
        Some(ring.map(place_of))
    }
}

/// The height, width and area of a section with `legs` along two flat faces square to each other,
/// each half of its face `bows` high (negative: hollow).
#[must_use]
pub fn square_size([a, b]: [f64; 2], bows: [f64; 2]) -> (f64, f64, f64) {
    let wide = a.det_hypot(b);
    let bow = 0.5 * (bows[0] + bows[1]);
    (
        a * b / wide + bows[0].max(bows[1]).max(0.0),
        wide,
        0.5 * a * b + 2.0 / 3.0 * wide * bow,
    )
}

/// The way up off the flat ramp that rises from the corner of the section `tip`, the end, to its whole
/// height over the corner `inner`.
#[must_use]
pub fn ramp(tip: &RingSection, inner: Vec3) -> Option<Vec3> {
    let along = (tip.corner - inner).normalized()?;
    (along * tip.high()? + tip.out * tip.corner.dist(inner)).normalized()
}

/// The half axes of the ellipsoid about `centre`, on the axis `up`, that takes in the `whole` section where
/// a rounded end begins and closes level with the corner at its `tip`; the first is the way to the tip.
#[must_use]
pub fn nose(centre: Vec3, up: Vec3, whole: &[Vec3], tip: Vec3) -> Option<[Vec3; 3]> {
    let middle = whole.get(whole.len() / 2)?;
    let flat = *middle - centre;
    let out = (flat - up * flat.dot(up)).normalized()?;
    let side = up.cross(out);
    let long = (tip - centre).dot(side);
    let wide = whole.iter().map(|p| p.dist(centre)).fold(0.0, f64::max) + CLEAR;
    if long == 0.0 {
        return None;
    }
    // (right-handed whichever way the tip lies)
    Some(if long > 0.0 {
        [side * long, up * wide, out * wide]
    } else {
        [side * long, out * wide, up * wide]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Legs of 4 and 3 on two faces square to each other, the corner at the origin: 5 wide, 2.4 deep.
    fn section() -> RingSection {
        RingSection {
            toes: [Vec3::new(4.0, 0.0, 0.0), Vec3::new(0.0, 3.0, 0.0)],
            corner: Vec3::new(0.0, 0.0, 0.0),
            out: Vec3::new(0.6, 0.8, 0.0),
            bow: 0.0,
        }
    }

    /// The second of two passes in the second of two layers. Its share: the outer 1.2 of the depth, the
    /// half of the width at the second toe, 2.5 to 5 along it. The ellipse's place out over the face is
    /// 1.05 x 0.6 x 1.41421 = 0.89095 from the middle at -0.6, and half the depth, 1.2, more: 1.49095 over
    /// the face, 3.75 along it.
    #[test]
    fn a_pass_lies_at_its_share_and_is_open_past_the_section() {
        let place = PassPlace {
            layer: 1,
            layers: 2,
            at: 1,
            of: 2,
            upright: false,
        };
        let ring = section().pass(&place, 0.0).unwrap();
        // (along the face from the first toe: (-0.8, 0.6))
        let top = Vec3::new(4.0 - 0.8 * 3.75, 0.6 * 3.75, 0.0) + section().out * 1.49095;
        assert!(ring[3].dist(top) < 1e-4, "{:?} {top:?}", ring[3]);
        let turns = |k: usize| {
            let [a, b, c] = [ring[k], ring[(k + 1) % 8], ring[(k + 2) % 8]];
            (b - a).cross(c - b).z
        };
        assert!((0..8).all(|k| turns(k) * turns(0) > 0.0), "{ring:?}");
        let (high, wide, area) = square_size([4.0, 3.0], [0.0; 2]);
        assert!((high - 2.4).abs() + (wide - 5.0).abs() + (area - 6.0).abs() < 1e-12);
    }

    /// A square 2 wide about (5, 0, 0), parted along x: a click at y = 3 names the half y > 0, whose way out is -y, one on
    /// the line the next click's; half its way round, 4, is on either side.
    #[test]
    fn a_ring_parts_in_two_halves() {
        let (at, up, along) = (
            Vec3::new(5.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
        );
        let (on, over, under) = (
            Vec3::new(9.0, 0.0, 2.0),
            Vec3::new(7.0, 3.0, 1.0),
            Vec3::new(1.0, -3.0, 0.0),
        );
        let square = [
            [6.0, 0.0],
            [6.0, 1.0],
            [4.0, 1.0],
            [4.0, 0.0],
            [4.0, -1.0],
            [6.0, -1.0],
            [6.0, 0.0],
        ]
        .map(|[x, y]| Vec3::new(x, y, 0.0));
        for (clicks, other, y) in [
            (vec![over, under], false, -1.0),
            (vec![over], true, 1.0),
            (vec![on, under], false, 1.0),
            (vec![on], false, -1.0),
        ] {
            let out = way_out_of_half(at, up, along, clicks, other);
            assert!(out.dist(Vec3::new(0.0, y, 0.0)) < 1e-12, "{out:?}");
            assert!((length_in_half(&square, at, out) - 4.0).abs() < 1e-12);
        }
    }

    /// The ramp from the end's corner is 2.4 high over the corner 2.4 back: 45 degrees. An ellipsoid about
    /// the axis z from a section 5 out along x to a tip 3 round to y: half axes 3, 5.01 and 5.01.
    #[test]
    fn an_end_slopes_or_rounds_to_its_corner() {
        let up = ramp(&section(), Vec3::new(0.0, 0.0, -2.4)).unwrap();
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!(
            up.dist(Vec3::new(0.6 * half, 0.8 * half, half)) < 1e-12,
            "{up:?}"
        );
        let axis = Vec3::new(0.0, 0.0, 1.0);
        for way in [1.0, -1.0] {
            let tip = Vec3::new(4.0, 3.0 * way, 0.0);
            let [a, b, c] = nose(
                Vec3::new(0.0, 0.0, 0.0),
                axis,
                &[Vec3::new(5.0, 0.0, 0.0)],
                tip,
            )
            .unwrap();
            assert!(a.dist(Vec3::new(0.0, 3.0 * way, 0.0)) < 1e-12, "{a:?}");
            assert!(a.cross(b).dot(c) > 0.0, "right-handed");
            assert!(
                (b.dot(b).sqrt() - 5.01).abs() < 1e-12 && (c.dot(c).sqrt() - 5.01).abs() < 1e-12
            );
        }
    }
}
