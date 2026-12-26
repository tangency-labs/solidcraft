//! A picture taken at an angle, laid flat (#39296): four corners of a rectangle of known size in
//! the photo say how the camera saw its plane, and the canvas shows that plane from straight
//! above, true to size. The design keeps the photo itself and these numbers; the straightened
//! picture is worked out from them wherever the canvas's picture is read.

use cad_geom::Aabb2;
use cad_geom::projective::Projective2;
use cad_values::Vec2;
use serde::{Deserialize, Serialize};

/// The most pixels of a photo that is straightened and of the picture it gives: the limit of
/// Canvas to Sketch.
pub const MAX_STRAIGHTENED_PIXELS: u64 = 40_000_000;

/// The ground farther from the camera than this many times the rectangle's farthest corner is left
/// out: it holds little but takes most of the picture, and beyond the horizon there is none.
pub const FARTHEST: f64 = 4.0;

/// What a straightened canvas saves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanvasPerspective {
    /// The rectangle's corners in the photo, in pixels as it shows (its orientation applied), from
    /// its top-left corner with y down; one after another, the first two along the rectangle's
    /// width.
    pub corners: [Vec2; 4],
    /// The rectangle's true width and height, in mm.
    pub width: f64,
    pub height: f64,
    /// The canvas's width and its own height, if it had one, before it was straightened: what
    /// taking it back returns to.
    pub width_before: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_before: Option<f64>,
}

impl CanvasPerspective {
    /// The straightened picture of a photo `pixels` wide and high. `None` when the numbers give
    /// none (a damaged design): the canvas then shows the photo as it is.
    #[must_use]
    pub fn straightened(&self, pixels: [u32; 2]) -> Option<Straightened> {
        let sized = |v: f64| v > 1e-6 && v < 1e7;
        if !(sized(self.width) && sized(self.height)) {
            return None;
        }
        // As seen, with y up, the corners run counter-clockwise from the bottom-left one or
        // clockwise from the top-left one: the width runs to the right from the first corner in
        // both, and the rectangle lies above or below it, so the picture is never mirrored.
        let up = -cad_geom::projective::quad_turn(self.corners)?;
        let (w, h) = (self.width, self.height * up);
        let rectangle = [Vec2::ZERO, Vec2::new(w, 0.0), Vec2::new(w, h), Vec2::new(0.0, h)];
        let to_plane = Projective2::between(self.corners, rectangle)?;
        let to_photo = to_plane.inverse()?;

        let farthest = self.corners.iter().map(|p| to_plane.weight(*p)).fold(f64::INFINITY, f64::min);
        let photo = Aabb2 { min: Vec2::ZERO, max: Vec2::new(f64::from(pixels[0]), f64::from(pixels[1])) };
        let (around, cut) = to_plane.image_box(photo, farthest / FARTHEST)?;
        let size = around.size();

        // As fine as the photo is where it shows the rectangle best.
        let finest = rectangle.iter().filter_map(|p| to_photo.stretch(*p)).fold(0.0, f64::max);
        let count = |fine: f64| {
            let side = |mm: f64| (mm * fine - 1e-6).ceil().max(1.0);
            [side(size.x), side(size.y)]
        };
        let most = MAX_STRAIGHTENED_PIXELS as f64;
        // The pixels per mm at which the sides, each a pixel longer for the rounding, hold `most`.
        let sum = size.x + size.y;
        let limit = 2.0 * (most - 1.0) / (sum + (sum * sum + 4.0 * size.x * size.y * (most - 1.0)).sqrt());
        let [x, y] = count(finest);
        let reduced = x * y > most;
        let fine = if reduced { limit } else { finest };
        let [x, y] = count(fine);
        let pixel = 1.0 / fine;
        (fine > 0.0 && pixel.is_finite() && x * y <= most).then_some(Straightened {
            to_plane,
            to_photo,
            photo: pixels,
            middle: Vec2::new(w, h) / 2.0,
            top_left: Vec2::new(around.min.x, around.max.y),
            pixel,
            pixels: [x as u32, y as u32],
            cut,
            kept_resolution: if reduced { fine / finest } else { 1.0 },
        })
    }
}

/// The picture a [`CanvasPerspective`] gives: its size, and where its pixels are in the photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Straightened {
    /// From a point of the photo, in pixels, to the rectangle's plane, in mm: the first corner is
    /// (0, 0), x runs along the width and y up.
    pub to_plane: Projective2,
    to_photo: Projective2,
    /// The photo's width and height in pixels.
    pub photo: [u32; 2],
    middle: Vec2,
    top_left: Vec2,
    /// How large one of its pixels is, in mm.
    pub pixel: f64,
    /// Its width and height in pixels.
    pub pixels: [u32; 2],
    /// Whether ground too far away ([`FARTHEST`]) was left out.
    pub cut: bool,
    /// Its resolution as a share of the photo's at its sharpest corner: below 1 only where the
    /// picture would pass [`MAX_STRAIGHTENED_PIXELS`].
    pub kept_resolution: f64,
}

impl Straightened {
    /// Its width on the plane, in mm.
    #[must_use]
    pub fn width(&self) -> f64 {
        f64::from(self.pixels[0]) * self.pixel
    }
    /// Its height on the plane, in mm.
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
        self.to_photo.apply(self.top_left + Vec2::new(p.x, -p.y) * self.pixel)
    }
    /// The point of the picture that shows a point of the photo; `None` beyond the horizon.
    #[must_use]
    pub fn picture_point(&self, p: Vec2) -> Option<Vec2> {
        let from = (self.to_plane.apply(p)? - self.top_left) / self.pixel;
        Some(Vec2::new(from.x, -from.y))
    }
}

#[cfg(test)]
mod tests {
    use solidcraft_geom::Vec2Geom;

    use super::*;

    fn flat(corners: [(f64, f64); 4], width: f64, height: f64, pixels: [u32; 2]) -> Option<Straightened> {
        let corners = corners.map(|(x, y)| Vec2::new(x, y));
        CanvasPerspective { corners, width, height, width_before: 60.0, height_before: None }.straightened(pixels)
    }

    /// A 40 x 24 mm rectangle seen from straight above, 5 pixels to the mm: the picture keeps its
    /// pixels, each where it was.
    #[test]
    fn a_straight_photo_keeps_its_pixels() {
        let f = flat([(50.0, 170.0), (250.0, 170.0), (250.0, 50.0), (50.0, 50.0)], 40.0, 24.0, [400, 300]).unwrap();
        assert_eq!((f.pixels, f.cut, f.kept_resolution), ([400, 300], false, 1.0));
        assert!((f.width() - 80.0).abs() < 1e-12 && (f.height() - 60.0).abs() < 1e-12);
        for p in [(0.0, 0.0), (400.0, 0.0), (400.0, 300.0), (17.5, 203.5)] {
            let p = Vec2::new(p.0, p.1);
            assert!(f.photo_point(p).unwrap().dist(p) < 1e-10, "{p:?}");
            assert!(f.picture_point(p).unwrap().dist(p) < 1e-10, "{p:?}");
        }
        assert!(f.middle().unwrap().dist(Vec2::new(150.0, 110.0)) < 1e-10);
    }

    /// Corners listed either way round give the picture the right way up and never mirrored: the
    /// first two run to the right.
    #[test]
    fn the_corners_may_go_either_way_round() {
        let below = flat([(50.0, 170.0), (250.0, 170.0), (250.0, 50.0), (50.0, 50.0)], 40.0, 24.0, [400, 300]).unwrap();
        let above = flat([(50.0, 50.0), (250.0, 50.0), (250.0, 170.0), (50.0, 170.0)], 40.0, 24.0, [400, 300]).unwrap();
        assert_eq!(below.pixels, above.pixels);
        for (f, first) in [(below, (50.0, 170.0)), (above, (50.0, 50.0))] {
            let (right, lower) = (Vec2::new(300.0, 120.0), Vec2::new(200.0, 220.0));
            assert!(f.picture_point(right).unwrap().dist(right) < 1e-10);
            assert!(f.picture_point(lower).unwrap().dist(lower) < 1e-10);
            assert!(f.to_plane.apply(Vec2::new(first.0, first.1)).unwrap().len() < 1e-12, "the first corner is (0, 0)");
        }
        // From the lower right corner upwards: that side becomes the bottom edge, so what was to
        // its left is above it.
        let turned = flat([(250.0, 170.0), (250.0, 50.0), (50.0, 50.0), (50.0, 170.0)], 24.0, 40.0, [400, 300]).unwrap();
        assert_eq!(turned.pixels, [300, 400]);
        assert!(turned.picture_point(Vec2::new(0.0, 300.0)).unwrap().len() < 1e-10);
    }

    /// The ground four times as far away as the rectangle's far side ends the picture. A 10 mm
    /// square, 100 pixels wide in front (y 200) and 50 behind (y 150), has its horizon at y 100:
    /// a row y shows the ground 1000 / (y - 100) - 10 mm away, 1 / (y - 100) times as far from
    /// the camera. Four times as far as y 150 is y 112.5, 70 mm away and 240 mm wide.
    #[test]
    fn far_ground_is_left_out() {
        let f = flat([(100.0, 200.0), (200.0, 200.0), (175.0, 150.0), (125.0, 150.0)], 10.0, 10.0, [300, 200]).unwrap();
        assert!(f.cut);
        // At the near corners a mm along the width is 10 pixels in x, one away from the camera 5
        // in x and 10 in y: the longest any mm gets there is the larger singular value.
        let finest = ((225.0 + 10625.0f64.sqrt()) / 2.0).sqrt();
        assert!((f.pixel - 1.0 / finest).abs() < 1e-12, "{}", f.pixel);
        assert_eq!(f.pixels, [240.0 * finest, 70.0 * finest].map(|v: f64| v.ceil() as u32));
        assert!(f.photo_point(Vec2::ZERO).unwrap().dist(Vec2::new(0.0, 112.5)) < 1e-9);
        // With the horizon out of the picture nothing is cut.
        assert!(!flat([(100.0, 200.0), (200.0, 200.0), (195.0, 150.0), (105.0, 150.0)], 10.0, 10.0, [300, 200]).unwrap().cut);
    }

    /// 300 pixels a mm across and 30 up: 20 x 200 mm at the finer of the two is 360 megapixels.
    #[test]
    fn a_picture_over_the_limit_is_made_coarser() {
        let f = flat([(0.0, 300.0), (3000.0, 300.0), (3000.0, 0.0), (0.0, 0.0)], 10.0, 10.0, [6000, 6000]).unwrap();
        let count = f.pixels.map(u64::from).iter().product::<u64>();
        assert!((39_900_000..=MAX_STRAIGHTENED_PIXELS).contains(&count), "{:?}", f.pixels);
        assert!((f.kept_resolution - 1.0 / 3.0).abs() < 1e-3, "{}", f.kept_resolution);
        assert!((f.width() - 20.0).abs() <= f.pixel && (f.height() - 200.0).abs() <= f.pixel);
    }

    /// Whatever a damaged design holds gives no picture or one within the limit, never a panic.
    #[test]
    fn damaged_numbers_give_no_picture() {
        let good = [(50.0, 170.0), (250.0, 170.0), (250.0, 50.0), (50.0, 50.0)];
        for (w, h) in [(0.0, 24.0), (40.0, -1.0), (f64::NAN, 24.0), (40.0, f64::INFINITY), (1e300, 1e-300)] {
            assert_eq!(flat(good, w, h, [400, 300]), None, "{w} x {h}");
        }
        assert_eq!(flat(good, 40.0, 24.0, [0, 0]), None);
        let [a, b, c, d] = good;
        for corners in [[a, c, b, d], [a, a, c, d], [a, b, (60.0, 160.0), d], [(f64::NAN, 0.0), b, c, d]] {
            assert_eq!(flat(corners, 40.0, 24.0, [400, 300]), None, "{corners:?}");
        }
        let tiny = [(0.0, 1e-9), (1e-9, 1e-9), (1e-9, 0.0), (0.0, 0.0)];
        for corners in [good, tiny, good.map(|(x, y)| (x * 1e6, y * 1e6)), good.map(|(x, y)| (x - 1e5, y)), good.map(|(x, y)| (x * 1e300, y))] {
            for size in [2e-6, 1.0, 9e6] {
                for pixels in [[1, 1], [400, 300], [u32::MAX, u32::MAX]] {
                    let Some(f) = flat(corners, size, 24.0, pixels) else { continue };
                    assert!(f.pixels.map(u64::from).iter().product::<u64>() <= MAX_STRAIGHTENED_PIXELS);
                    assert!(f.pixels.iter().all(|n| *n > 0) && f.pixel.is_finite() && f.pixel > 0.0);
                }
            }
        }
    }
}
