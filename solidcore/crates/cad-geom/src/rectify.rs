//! A photo of something flat, laid flat (rectified): the corners of a rectangle of known size in it
//! fix how the camera saw its plane ([`Projective2`]), and a grid of square pixels on that plane
//! says which point of the photo each pixel of the straight picture shows.

use cad_values::Vec2;

use crate::Aabb2;
use crate::projective::{Projective2, quad_turn};

/// The straight picture of a photo: its size, and where its pixels are in the photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rectified {
    /// From a point of the photo, in pixels, to the rectangle's plane: the first corner is (0, 0),
    /// x runs along the width and y up.
    pub to_plane: Projective2,
    to_photo: Projective2,
    /// The photo's width and height in pixels.
    pub photo: [u32; 2],
    middle: Vec2,
    top_left: Vec2,
    /// How large one of its pixels is on the plane.
    pub pixel: f64,
    /// Its width and height in pixels.
    pub pixels: [u32; 2],
    /// Whether ground too far away was left out.
    pub cut: bool,
    /// The [`weight`](Projective2::weight) of the farthest ground it shows.
    least: f64,
    /// Its resolution as a share of the photo's at its sharpest corner: below 1 only where the
    /// picture would have too many pixels.
    pub kept_resolution: f64,
}

impl Rectified {
    /// The picture of a photo `photo` pixels wide and high. `corners` are those of a rectangle
    /// `size` large in it, in pixels from its top-left corner with y down; one after another, the
    /// first two along the rectangle's width.
    ///
    /// The ground more than `farthest` times as far from the camera as the rectangle's farthest
    /// corner is left out: it holds little but takes most of the picture, and beyond the horizon
    /// there is none. The picture is as fine as the photo is where it shows the rectangle best, or
    /// coarser, so that it has at most `most` pixels. `None` when the numbers give no picture.
    #[must_use]
    pub fn new(
        corners: [Vec2; 4],
        size: Vec2,
        photo: [u32; 2],
        farthest: f64,
        most: u64,
    ) -> Option<Self> {
        if !(size.x > 0.0 && size.y > 0.0) {
            return None;
        }
        // As seen, with y up, the corners run counter-clockwise from the bottom-left one or
        // clockwise from the top-left one: the width runs to the right from the first corner in
        // both, and the rectangle lies above or below it, so the picture is never mirrored.
        let up = -quad_turn(corners)?;
        let (w, h) = (size.x, size.y * up);
        let rectangle = [
            Vec2::ZERO,
            Vec2::new(w, 0.0),
            Vec2::new(w, h),
            Vec2::new(0.0, h),
        ];
        let to_plane = Projective2::between(corners, rectangle)?;
        let to_photo = to_plane.inverse()?;

        let last = corners.iter().map(|p| to_plane.weight(*p));
        let least = last.fold(f64::INFINITY, f64::min) / farthest;
        let all = Aabb2 {
            min: Vec2::ZERO,
            max: Vec2::new(f64::from(photo[0]), f64::from(photo[1])),
        };
        let (around, cut) = to_plane.image_box(all, least)?;

        let finest = rectangle.iter().filter_map(|p| to_photo.stretch(*p));
        let finest = finest.fold(0.0, f64::max);
        let (fine, [x, y]) = grid(around.size(), finest, most as f64);
        let pixel = 1.0 / fine;
        (fine > 0.0 && pixel.is_finite() && x * y <= most as f64).then_some(Self {
            to_plane,
            to_photo,
            photo,
            middle: Vec2::new(w, h) / 2.0,
            top_left: Vec2::new(around.min.x, around.max.y),
            pixel,
            pixels: [x as u32, y as u32],
            cut,
            least,
            kept_resolution: if fine < finest { fine / finest } else { 1.0 },
        })
    }

    /// Its width on the plane.
    #[must_use]
    pub fn width(&self) -> f64 {
        f64::from(self.pixels[0]) * self.pixel
    }

    /// Its height on the plane.
    #[must_use]
    pub fn height(&self) -> f64 {
        f64::from(self.pixels[1]) * self.pixel
    }

    /// The point of the photo that shows the rectangle's middle, in pixels.
    #[must_use]
    pub fn middle(&self) -> Option<Vec2> {
        self.to_photo.apply(self.middle)
    }

    /// The point of the photo that a point of the picture shows, both in pixels from the top-left
    /// corner; `None` beyond the horizon.
    #[must_use]
    pub fn photo_point(&self, p: Vec2) -> Option<Vec2> {
        let on_plane = self.top_left + Vec2::new(p.x, -p.y) * self.pixel;
        self.to_photo.apply(on_plane)
    }

    /// The point of the picture that shows a point of the photo; `None` beyond the horizon.
    #[must_use]
    pub fn picture_point(&self, p: Vec2) -> Option<Vec2> {
        let from = (self.to_plane.apply(p)? - self.top_left) / self.pixel;
        Some(Vec2::new(from.x, -from.y))
    }

    /// Where pixel `at` of the picture, drawn `drawn` pixels wide and high, looks in a copy of the
    /// photo of `copy` pixels: whole numbers are the middles of the copy's pixels. `None` outside
    /// the photo, and for ground too far away: the box around the ground it shows has more of that
    /// in its corners.
    #[must_use]
    pub fn sample(&self, at: [u32; 2], drawn: [u32; 2], copy: [u32; 2]) -> Option<Vec2> {
        let [x, y] = at.map(|v| f64::from(v) + 0.5);
        let [drawn_w, drawn_h] = drawn.map(f64::from);
        let [w, h] = self.pixels.map(f64::from);
        let p = self.photo_point(Vec2::new(x * (w / drawn_w), y * (h / drawn_h)))?;
        let [photo_w, photo_h] = self.photo.map(f64::from);
        let [copy_w, copy_h] = copy.map(f64::from);
        let in_photo = (0.0..=photo_w).contains(&p.x) && (0.0..=photo_h).contains(&p.y);
        (in_photo && self.to_plane.weight(p) >= self.least).then(|| {
            Vec2::new(
                p.x * (copy_w / photo_w) - 0.5,
                p.y * (copy_h / photo_h) - 0.5,
            )
        })
    }
}

/// The resolution of a grid of square pixels over a box of `size`, `finest` pixels per unit of
/// length or as many as leave it no more than `most` pixels, and its pixels each way.
fn grid(size: Vec2, finest: f64, most: f64) -> (f64, [f64; 2]) {
    // A side that is a whole number of pixels stays one, whatever its rounding.
    let side = |length: f64, fine: f64| (length * fine - 1e-6).ceil().max(1.0);
    let count = |fine: f64| [side(size.x, fine), side(size.y, fine)];
    let [x, y] = count(finest);
    if x * y <= most {
        return (finest, [x, y]);
    }
    // Where the sides, each a pixel longer for the rounding, hold `most` pixels.
    let sum = size.x + size.y;
    let fine =
        2.0 * (most - 1.0) / (sum + (sum * sum + 4.0 * size.x * size.y * (most - 1.0)).sqrt());
    (fine, count(fine))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    /// As a canvas asks for it.
    const FARTHEST: f64 = 4.0;
    const MOST: u64 = 40_000_000;

    const STRAIGHT: [(f64, f64); 4] = [(50.0, 170.0), (250.0, 170.0), (250.0, 50.0), (50.0, 50.0)];

    fn flat(corners: [(f64, f64); 4], w: f64, h: f64, photo: [u32; 2]) -> Option<Rectified> {
        let corners = corners.map(|(x, y)| Vec2::new(x, y));
        Rectified::new(corners, Vec2::new(w, h), photo, FARTHEST, MOST)
    }

    /// A 40 × 24 mm rectangle seen from straight above, 5 pixels to the mm: the picture keeps its
    /// pixels, each where it was.
    #[test]
    fn a_straight_photo_keeps_its_pixels() {
        let f = flat(STRAIGHT, 40.0, 24.0, [400, 300]).unwrap();
        assert_eq!(
            (f.pixels, f.cut, f.kept_resolution),
            ([400, 300], false, 1.0)
        );
        assert!((f.width() - 80.0).abs() < 1e-12 && (f.height() - 60.0).abs() < 1e-12);
        for p in [(0.0, 0.0), (400.0, 0.0), (400.0, 300.0), (17.5, 203.5)] {
            let p = Vec2::new(p.0, p.1);
            assert!(f.photo_point(p).unwrap().dist(p) < 1e-10, "{p:?}");
            assert!(f.picture_point(p).unwrap().dist(p) < 1e-10, "{p:?}");
        }
        assert!(f.middle().unwrap().dist(Vec2::new(150.0, 110.0)) < 1e-10);
        // Each pixel shows itself, also when both pictures are drawn at half the size. A copy of
        // the photo at half the size alone has the middles of pixels 0 and 1 at -0.25 and 0.25.
        for (at, drawn, copy, want) in [
            ([17, 203], [400, 300], [400, 300], (17.0, 203.0)),
            ([17, 103], [200, 150], [200, 150], (17.0, 103.0)),
            ([1, 0], [400, 300], [200, 150], (0.25, -0.25)),
        ] {
            let p = f.sample(at, drawn, copy).unwrap();
            assert!(p.dist(Vec2::new(want.0, want.1)) < 1e-10, "{at:?}: {p:?}");
        }
    }

    /// Corners listed either way round give the picture the right way up and never mirrored: the
    /// first two run to the right.
    #[test]
    fn the_corners_may_go_either_way_round() {
        let [a, b, c, d] = STRAIGHT;
        let below = flat(STRAIGHT, 40.0, 24.0, [400, 300]).unwrap();
        let above = flat([d, c, b, a], 40.0, 24.0, [400, 300]).unwrap();
        assert_eq!(below.pixels, above.pixels);
        for (f, first) in [(below, a), (above, d)] {
            let (right, lower) = (Vec2::new(300.0, 120.0), Vec2::new(200.0, 220.0));
            assert!(f.picture_point(right).unwrap().dist(right) < 1e-10);
            assert!(f.picture_point(lower).unwrap().dist(lower) < 1e-10);
            // The first corner is (0, 0).
            let first = f.to_plane.apply(Vec2::new(first.0, first.1)).unwrap();
            assert!(first.len() < 1e-12, "{first:?}");
        }
        // From the lower right corner upwards: that side becomes the bottom edge, so what was to
        // its left is above it.
        let turned = flat([b, c, d, a], 24.0, 40.0, [400, 300]).unwrap();
        assert_eq!(turned.pixels, [300, 400]);
        let corner = turned.picture_point(Vec2::new(0.0, 300.0)).unwrap();
        assert!(corner.len() < 1e-10, "{corner:?}");
    }

    /// The ground four times as far away as the rectangle's far side ends the picture. A 10 mm
    /// square, 100 pixels wide in front (y 200) and 50 behind (y 150), has its horizon at y 100:
    /// a row y shows the ground 1000 / (y - 100) - 10 mm away, 1 / (y - 100) times as far from
    /// the camera. Four times as far as y 150 is y 112.5, 70 mm away and 240 mm wide.
    #[test]
    fn far_ground_is_left_out() {
        let square = |inset: f64| {
            [
                (100.0, 200.0),
                (200.0, 200.0),
                (200.0 - inset, 150.0),
                (100.0 + inset, 150.0),
            ]
        };
        let f = flat(square(25.0), 10.0, 10.0, [300, 200]).unwrap();
        assert!(f.cut);
        // At the near corners a mm along the width is 10 pixels in x, one away from the camera 5
        // in x and 10 in y: the longest any mm gets there is the larger singular value.
        let finest = ((225.0 + 10625.0f64.sqrt()) / 2.0).sqrt();
        assert!((f.pixel - 1.0 / finest).abs() < 1e-12, "{}", f.pixel);
        let sides = [240.0 * finest, 70.0 * finest].map(|v: f64| v.ceil() as u32);
        assert_eq!(f.pixels, sides);
        let first = f.photo_point(Vec2::ZERO).unwrap();
        assert!(first.dist(Vec2::new(0.0, 112.5)) < 1e-9, "{first:?}");
        // The near edge of the photo shows 30 mm of the ground, in the middle of the 240: the
        // lower left pixel of the picture is outside the photo.
        let [w, h] = f.pixels;
        assert_eq!(f.sample([0, h - 1], [w, h], f.photo), None);
        assert!(f.sample([w / 2, h - 1], [w, h], f.photo).is_some());
        // With the horizon out of the picture nothing is cut.
        assert!(!flat(square(5.0), 10.0, 10.0, [300, 200]).unwrap().cut);
    }

    /// Seen over a corner, the far ground ends on a line across the picture. A 100 mm square whose
    /// point (100 u, 100 v) is at (100 u, 100 v) / (1 + u + v) in the photo: 1 + u + v is how many
    /// times as far from the camera it lies as the first corner, 3 at the far corner, so the
    /// ground ends at 12. The photo's edges show it up to there, (1100, 0) and (0, 1100), and the
    /// box around them holds ground up to 23 times as far away.
    #[test]
    fn far_ground_in_the_corner_of_the_picture_is_left_out() {
        let corners = [
            (0.0, 0.0),
            (50.0, 0.0),
            (100.0 / 3.0, 100.0 / 3.0),
            (0.0, 50.0),
        ];
        let f = flat(corners, 100.0, 100.0, [100, 100]).unwrap();
        assert!(f.cut);
        assert!((f.width() - 1100.0).abs() <= f.pixel && (f.height() - 1100.0).abs() <= f.pixel);
        // 21 times as far away, 7 times the far corner, and either side of the line at 12.
        for (u, v, shown) in [
            (1.0, 1.0, true),
            (10.0, 0.5, true),
            (5.4, 5.5, true),
            (5.6, 5.5, false),
            (0.5, 10.7, false),
            (10.0, 10.0, false),
        ] {
            let in_photo = Vec2::new(u, v) * (100.0 / (1.0 + u + v));
            let at = f.picture_point(in_photo).unwrap();
            let at = [at.x as u32, at.y as u32];
            let seen = f.sample(at, f.pixels, f.photo);
            assert_eq!(seen.is_some(), shown, "({u}, {v}): {seen:?}");
            // Pixel (0, 0) has its middle at (0, 0), half a pixel in from the photo's corner.
            let middle = in_photo - Vec2::new(0.5, 0.5);
            assert!(seen.is_none_or(|p| p.dist(middle) < 0.5), "{seen:?}");
        }
    }

    /// 300 pixels a mm across and 30 up: 20 × 200 mm at the finer of the two is 360 megapixels.
    #[test]
    fn a_picture_over_the_limit_is_made_coarser() {
        let corners = [(0.0, 300.0), (3000.0, 300.0), (3000.0, 0.0), (0.0, 0.0)];
        let f = flat(corners, 10.0, 10.0, [6000, 6000]).unwrap();
        let count = f.pixels.map(u64::from).iter().product::<u64>();
        assert!((39_900_000..=MOST).contains(&count), "{:?}", f.pixels);
        assert!(
            (f.kept_resolution - 1.0 / 3.0).abs() < 1e-3,
            "{}",
            f.kept_resolution
        );
        assert!((f.width() - 20.0).abs() <= f.pixel && (f.height() - 200.0).abs() <= f.pixel);
    }

    /// Whatever the numbers are, there is no picture or one within the limit, never a panic.
    #[test]
    fn damaged_numbers_give_no_picture() {
        for (w, h) in [
            (0.0, 24.0),
            (40.0, -1.0),
            (f64::NAN, 24.0),
            (40.0, f64::INFINITY),
        ] {
            assert_eq!(flat(STRAIGHT, w, h, [400, 300]), None, "{w} x {h}");
        }
        assert_eq!(flat(STRAIGHT, 40.0, 24.0, [0, 0]), None);
        let [a, b, c, d] = STRAIGHT;
        for corners in [
            [a, c, b, d],
            [a, a, c, d],
            [a, b, (60.0, 160.0), d],
            [(f64::NAN, 0.0), b, c, d],
        ] {
            assert_eq!(flat(corners, 40.0, 24.0, [400, 300]), None, "{corners:?}");
        }
        for corners in [
            STRAIGHT,
            [(0.0, 1e-9), (1e-9, 1e-9), (1e-9, 0.0), (0.0, 0.0)],
            STRAIGHT.map(|(x, y)| (x * 1e6, y * 1e6)),
            STRAIGHT.map(|(x, y)| (x - 1e5, y)),
            STRAIGHT.map(|(x, y)| (x * 1e300, y)),
        ] {
            for size in [1e-300, 2e-6, 1.0, 9e6, 1e300] {
                for photo in [[1, 1], [400, 300], [u32::MAX, u32::MAX]] {
                    let Some(f) = flat(corners, size, 24.0, photo) else {
                        continue;
                    };
                    assert!(f.pixels.map(u64::from).iter().product::<u64>() <= MOST);
                    assert!(f.pixels.iter().all(|n| *n > 0));
                    assert!(f.pixel.is_finite() && f.pixel > 0.0);
                }
            }
        }
    }
}
