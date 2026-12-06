//! The image as a relief reads it: smoothed to what triangles of the resolution can follow, the
//! triangle side it asks at each image point, and the level it raises there. A solid's face and a
//! mesh body's surface lay their points into the image each in its own way; both then ask here.

use std::borrow::Cow;

use crate::{GRADE, Grey, Relief};

/// The image laid `iw` × `ih` mm, smoothed and measured once.
pub(crate) struct Picture<'a> {
    image: Cow<'a, Grey>,
    /// The original image's pixels, and its size on the model (mm).
    w: f64,
    h: f64,
    iw: f64,
    ih: f64,
    /// The smoothed image's pixels in the original's.
    sx: f64,
    sy: f64,
    /// The smoothed image's pixel (mm), the smaller way.
    pixel_mm: f64,
    /// Each smoothed pixel's distance to the nearest slope (pixels); `None` for an image of one
    /// level.
    detail: Option<Vec<f32>>,
    /// How steep the relief rises at each smoothed pixel (height over width).
    steepness: Vec<f64>,
    tile: bool,
    resolution: f64,
    finer: f64,
}

impl<'a> Picture<'a> {
    /// `image` as `r` lays it, `iw` × `ih` mm, its steep walls' triangles at most `finer` times
    /// finer than the resolution.
    pub(crate) fn new(image: &'a Grey, r: &Relief, iw: f64, ih: f64, finer: f64) -> Picture<'a> {
        let (w, h) = (image.width() as f64, image.height() as f64);
        // The image as the triangles can follow it, its pixels `sx` × `sy` of the image's. Tiled,
        // every tile looks up the one image: its smoothing, slopes and steepness are worked out
        // once for all of them.
        let (smooth, [sx, sy]) = image.smoothed(r.resolution * w / iw, r.tile);
        let (mm_x, mm_y) = (iw / w * sx, ih / h * sy);
        let detail = smooth.detail_distance();
        // How steep the relief rises at each pixel (height over width): a wall steeper than its
        // run takes triangles finer by as much (at most `finer` times), so it is cut into enough
        // triangles to follow it rather than across it.
        let g = smooth.as_ref();
        let steepness: Vec<f64> = (0..g.height())
            .flat_map(|j| (0..g.width()).map(move |i| (i as f64 + 0.5, j as f64 + 0.5)))
            .map(|(x, y)| {
                let (gx, gy) = ((g.at(x + 1.0, y) - g.at(x - 1.0, y)) / 2.0, (g.at(x, y + 1.0) - g.at(x, y - 1.0)) / 2.0);
                r.height * ((gx / mm_x).powi(2) + (gy / mm_y).powi(2)).sqrt()
            })
            .collect();
        Picture { image: smooth, w, h, iw, ih, sx, sy, pixel_mm: mm_x.min(mm_y), detail, steepness, tile: r.tile, resolution: r.resolution, finer }
    }

    /// Whether the image has a slope anywhere: one of a single level asks no size of its own.
    pub(crate) fn has_detail(&self) -> bool {
        self.detail.is_some()
    }

    /// Image millimetres (from its centre, x right, y up) to the original's pixels (x right, y
    /// down from the top-left corner).
    fn to_pixels(&self, xy: [f64; 2]) -> [f64; 2] {
        [(xy[0] / self.iw + 0.5) * self.w, (0.5 - xy[1] / self.ih) * self.h]
    }

    /// The longest triangle side asked at the image point `xy` (mm): the resolution where the
    /// image has a slope (finer on a steep wall), growing with the distance from the nearest
    /// slope, past the image's edge too. NaN for an image of one level.
    pub(crate) fn size(&self, xy: [f64; 2]) -> f64 {
        let Some(distances) = self.detail.as_ref() else {
            return f64::NAN;
        };
        let [px, py] = self.to_pixels(xy);
        let (sw, sh) = (self.image.width() as f64, self.image.height() as f64);
        let (px, py) = if self.tile { ((px / self.sx).rem_euclid(sw), (py / self.sy).rem_euclid(sh)) } else { (px / self.sx, py / self.sy) };
        // Past the image's edge: the distance to the edge, plus the nearest slope's from there.
        let cx = px.clamp(0.0, sw - 1e-9);
        let cy = py.clamp(0.0, sh - 1e-9);
        let outside = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
        let k = cy as usize * self.image.width() + cx as usize;
        let at = distances.get(k).copied().map_or(f64::INFINITY, f64::from);
        let steep = self.steepness.get(k).copied().unwrap_or(0.0);
        self.resolution / steep.clamp(1.0, self.finer.max(1.0)) + GRADE * (outside + at) * self.pixel_mm
    }

    /// What the image has at `xy` (mm). Past its edge the image is dark (unless tiled), and its
    /// level fades there over half a smoothed pixel rather than stepping: a step at the edge of an
    /// image light to its border would tip over the triangles it cuts on a slope (an earlier
    /// relief's walls).
    pub(crate) fn level(&self, xy: [f64; 2]) -> Level {
        let [px, py] = self.to_pixels(xy);
        let (x, y) = (px / self.sx, py / self.sy);
        // What `at` gives an image light all over: 1 inside, fading to 0 over the half pixel past
        // the edge.
        let cover = |t: f64, n: f64| (t.min(n - t) + 0.5).clamp(0.0, 1.0);
        let covered = if self.tile { 1.0 } else { cover(x, self.image.width() as f64) * cover(y, self.image.height() as f64) };
        Level { light: self.image.at(x, y), covered }
    }
}

/// What an image has at a point: how light it is, and how much of the point it covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Level {
    light: f64,
    covered: f64,
}

impl Level {
    /// The share of the height the image raises here, in [0, 1]: its light, or with dark high
    /// (`invert`) its coverage less its light, so past its edge it is dark as well.
    pub(crate) fn raised(self, invert: bool) -> f64 {
        if invert { (self.covered - self.light).max(0.0) } else { self.light }
    }
}
