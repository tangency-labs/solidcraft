//! The image as a relief reads it: smoothed to what triangles of the resolution can follow, the
//! triangle side it asks at each image point, and the level it raises there. A solid's face and a
//! mesh body's surface lay their points into the image each in its own way; both then ask here.

use std::borrow::Cow;

use crate::{GRADE, Grey, Relief};

/// The image laid `iw` × `ih` mm, smoothed and measured once.
pub(crate) struct Picture<'a> {
    image: Cow<'a, Grey>,
    /// How much of each of its columns and rows the image covers, and how many of its pixels at each
    /// edge lie past the original's ([`Smoothed`](crate::Smoothed)).
    cover: [Vec<f64>; 2],
    margin: f64,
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
    /// `image` as `r` reads and lays it, `iw` × `ih` mm, its steep walls' triangles at most `finer`
    /// times finer than the resolution.
    pub(crate) fn new(image: &'a Grey, r: &Relief, iw: f64, ih: f64, finer: f64) -> Picture<'a> {
        let (w, h) = (image.width() as f64, image.height() as f64);
        // The image as the triangles can follow it, its pixels `sx` × `sy` of the image's. Tiled,
        // every tile looks up the one image: its smoothing, slopes and steepness are worked out
        // once for all of them.
        let cell = r.resolution * w / iw;
        let (smooth, [sx, sy], margin, cover) = match r.tones.read(image, iw / w, r.tile) {
            Cow::Borrowed(read) => {
                let s = read.smoothed(cell, r.tile);
                (s.image, s.step, s.margin, s.cover)
            }
            Cow::Owned(read) => {
                let s = read.smoothed(cell, r.tile);
                (Cow::Owned(s.image.into_owned()), s.step, s.margin, s.cover)
            }
        };
        let (mm_x, mm_y) = (iw / w * sx, ih / h * sy);
        // With dark high, or the whole image lifted, the relief has a wall all round the image,
        // whatever its levels there.
        let edge = r.laid_for().invert && !r.tile;
        let detail = smooth.detail_distance(edge.then_some(&cover));
        // How steep the relief rises at each pixel (height over width): a wall steeper than its
        // run takes triangles finer by as much (at most `finer` times), so it is cut into enough
        // triangles to follow it rather than across it.
        let g = smooth.as_ref();
        let steepness: Vec<f64> = (0..g.height())
            .flat_map(|j| (0..g.width()).map(move |i| (i as f64 + 0.5, j as f64 + 0.5)))
            .map(|(x, y)| {
                let (gx, gy) = ((g.at(x + 1.0, y) - g.at(x - 1.0, y)) / 2.0, (g.at(x, y + 1.0) - g.at(x, y - 1.0)) / 2.0);
                let (cx, cy) = (
                    (covered(&cover, x + 1.0, y) - covered(&cover, x - 1.0, y)) / 2.0,
                    (covered(&cover, x, y + 1.0) - covered(&cover, x, y - 1.0)) / 2.0,
                );
                let rise = |x: f64, y: f64| ((x / mm_x).powi(2) + (y / mm_y).powi(2)).sqrt();
                let wall = if edge { (r.height + r.base.abs()) * rise(cx, cy) } else { 0.0 };
                (r.height * rise(gx, gy)).max(wall)
            })
            .collect();
        Picture {
            image: smooth,
            cover,
            margin: margin as f64,
            w,
            h,
            iw,
            ih,
            sx,
            sy,
            pixel_mm: mm_x.min(mm_y),
            detail,
            steepness,
            tile: r.tile,
            resolution: r.resolution,
            finer,
        }
    }

    /// Whether the image has a slope anywhere: one of a single level asks no size of its own.
    pub(crate) fn has_detail(&self) -> bool {
        self.detail.is_some()
    }

    /// Image millimetres (from its centre, x right, y up) to the smoothed image's pixels (x right,
    /// y down from its top-left corner).
    fn to_pixels(&self, xy: [f64; 2]) -> [f64; 2] {
        let (x, y) = ((xy[0] / self.iw + 0.5) * self.w, (0.5 - xy[1] / self.ih) * self.h);
        [x / self.sx + self.margin, y / self.sy + self.margin]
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
        let (px, py) = if self.tile { (px.rem_euclid(sw), py.rem_euclid(sh)) } else { (px, py) };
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
    /// level and its cover fade there alike, as it is smoothed, rather than stepping: a step at the
    /// edge of an image light to its border would tip over the triangles it cuts on a slope (an
    /// earlier relief's walls).
    pub(crate) fn level(&self, xy: [f64; 2]) -> Level {
        let [x, y] = self.to_pixels(xy);
        let covered = if self.tile { 1.0 } else { covered(&self.cover, x, y) };
        Level { light: self.image.at(x, y), covered }
    }
}

/// How much of the point `(x, y)` (in smoothed pixels) an image covers whose columns and rows it
/// covers by `cover`: what [`Grey::at`] would give an image light all over, smoothed alike.
fn covered(cover: &[Vec<f64>; 2], x: f64, y: f64) -> f64 {
    let [across, down] = cover;
    let at = |share: &[f64], t: f64| {
        let t = t - 0.5;
        let i = t.floor();
        let get = |i: f64| if i >= 0.0 { share.get(i as usize).copied().unwrap_or(0.0) } else { 0.0 };
        get(i) * (1.0 - (t - i)) + get(i + 1.0) * (t - i)
    };
    at(across, x) * at(down, y)
}

/// Two shares of the height closer than this are the same: the image's levels are rounded a little
/// coarser than its cover.
const ROUNDED: f64 = 1e-6;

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
        if !invert {
            return self.light;
        }
        let dark = self.covered - self.light;
        if dark > ROUNDED { dark } else { 0.0 }
    }

    /// Whether no relief moves the point: the image neither covers it nor is light there.
    pub(crate) fn nothing(self) -> bool {
        self.light == 0.0 && self.covered == 0.0
    }

    /// The most a relief laid as `r` ([`Relief::laid_for`]) moves the point (mm). With a base offset,
    /// light and dark high are laid alike: the whole height then counts wherever the image covers.
    pub(crate) fn climb(self, r: &Relief) -> f64 {
        if r.base == 0.0 { r.height * self.raised(r.invert) } else { (r.height + r.base.abs()) * self.covered }
    }

    /// How much of the point the image covers, in [0, 1].
    pub(crate) fn covered(self) -> f64 {
        self.covered
    }
}
