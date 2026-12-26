//! A picture taken at an angle, laid flat (#39296): four corners of a rectangle of known size in
//! the photo say how the camera saw its plane, and the canvas shows that plane from straight
//! above, true to size. The design keeps the photo itself and these numbers; the straightened
//! picture is worked out from them wherever the canvas's picture is read.

/// The picture a [`CanvasPerspective`] gives, on a plane in mm.
pub use cad_geom::rectify::Rectified as Straightened;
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
        Straightened::new(self.corners, Vec2::new(self.width, self.height), pixels, FARTHEST, MAX_STRAIGHTENED_PIXELS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A design keeps whatever numbers it was saved with: sizes no rectangle on a canvas has show
    /// the photo as it is, and the largest picture stays within the limit.
    #[test]
    fn damaged_sizes_give_no_picture() {
        let corners = [(50.0, 170.0), (250.0, 170.0), (250.0, 50.0), (50.0, 50.0)].map(|(x, y)| Vec2::new(x, y));
        let flat = |width: f64, height: f64, pixels: [u32; 2]| {
            CanvasPerspective { corners, width, height, width_before: 60.0, height_before: None }.straightened(pixels)
        };
        for (w, h) in [(0.0, 24.0), (40.0, -1.0), (f64::NAN, 24.0), (40.0, f64::INFINITY), (1e300, 1e-300), (40.0, 1e-7), (2e7, 24.0)] {
            assert_eq!(flat(w, h, [400, 300]), None, "{w} x {h}");
        }
        assert_eq!(flat(40.0, 24.0, [400, 300]).unwrap().pixels, [400, 300]);
        let large = flat(40.0, 24.0, [40_000, 30_000]).unwrap();
        assert!(large.pixels.map(u64::from).iter().product::<u64>() <= MAX_STRAIGHTENED_PIXELS && large.kept_resolution < 1.0);
    }
}
