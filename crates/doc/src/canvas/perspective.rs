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
