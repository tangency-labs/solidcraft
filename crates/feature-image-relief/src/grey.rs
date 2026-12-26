//! The image as grey levels: light is 1, dark is 0, a transparent pixel dark. Sampled bilinearly,
//! with everything past the image's edge dark, so a light image stands up from the face at its
//! edge rather than spreading over the face; or, tiled, the image again past each edge.

use std::borrow::Cow;

use image::ImageDecoder;
use image::metadata::Orientation;

use crate::ReliefError;

/// The most pixels an image may have: 4096 × 4096.
pub const MAX_PIXELS: u64 = 4096 * 4096;

/// Two grey levels closer than this are the same level (an eight-bit step is 1/255).
const SAME: f32 = 0.5 / 255.0;

/// An image's grey levels, row by row from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Grey {
    width: usize,
    height: usize,
    values: Vec<f32>,
    /// Tiled: past each edge the image starts again, rather than dark.
    tiled: bool,
}

/// An image as triangles can follow it ([`Grey::smoothed`]).
pub struct Smoothed<'a> {
    pub image: Cow<'a, Grey>,
    /// The size of its pixels in the original's (across, down).
    pub step: [f64; 2],
    /// How many of its pixels at each edge lie past the original's, where that fades out.
    pub margin: usize,
    /// How much of each of its columns and of its rows the original covers: 1 inside, fading at the
    /// edges as an image light all over does. A pixel's share is its column's times its row's.
    pub cover: [Vec<f64>; 2],
}

/// An image file's format (`png` or `jpeg`) and pixel size as it is meant to be seen (a photo may
/// be stored on its side, with a note to turn it), read from its header.
///
/// # Errors
/// [`ReliefError::Image`] for bytes that are not a PNG or JPEG image, or an image of no pixels or more
/// than [`MAX_PIXELS`].
pub fn image_info(bytes: &[u8]) -> Result<(&'static str, u32, u32), ReliefError> {
    let (format, decoder, turned) = open(bytes)?;
    let (w, h) = decoder.dimensions();
    Ok(if on_its_side(turned) { (format, h, w) } else { (format, w, h) })
}

/// The image in `bytes`, its header read: its format, its decoder and how it is to be turned.
fn open(bytes: &[u8]) -> Result<(&'static str, impl ImageDecoder + '_, Orientation), ReliefError> {
    let unread = |e: image::ImageError| ReliefError::Image(e.to_string());
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| ReliefError::Image(e.to_string()))?;
    let format = match reader.format() {
        Some(image::ImageFormat::Png) => "png",
        Some(image::ImageFormat::Jpeg) => "jpeg",
        _ => return Err(ReliefError::Image("not a PNG or JPEG image".into())),
    };
    let mut decoder = reader.into_decoder().map_err(unread)?;
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    if pixels == 0 || pixels > MAX_PIXELS {
        return Err(ReliefError::Image(format!("an image of {w} × {h} pixels; at most 16.7 million in all (4096 × 4096)")));
    }
    // A note on turning it that cannot be read is no reason to refuse the image.
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    Ok((format, decoder, turned))
}

fn on_its_side(turned: Orientation) -> bool {
    matches!(turned, Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH)
}

impl Grey {
    /// A PNG or JPEG image read as grey levels, turned as it is meant to be seen: the luma of its
    /// colour, times its alpha.
    ///
    /// # Errors
    /// As [`image_info`].
    pub fn decode(bytes: &[u8]) -> Result<Grey, ReliefError> {
        let (_, decoder, turned) = open(bytes)?;
        let mut decoded = image::DynamicImage::from_decoder(decoder).map_err(|e| ReliefError::Image(e.to_string()))?;
        decoded.apply_orientation(turned);
        let la = decoded.to_luma_alpha32f();
        let (w, h) = la.dimensions();
        let values = la.pixels().map(|p| p.0[0].clamp(0.0, 1.0) * p.0[1].clamp(0.0, 1.0)).collect();
        Grey::new(w as usize, h as usize, values).ok_or_else(|| ReliefError::Image("an image of no pixels".into()))
    }

    /// Grey levels given row by row from the top, each in [0, 1]; `None` unless there are
    /// `width × height` of them and that is at least one.
    #[must_use]
    pub fn new(width: usize, height: usize, values: Vec<f32>) -> Option<Grey> {
        let n = width.checked_mul(height)?;
        (n > 0 && values.len() == n).then(|| Grey {
            width,
            height,
            values: values.into_iter().map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }).collect(),
            tiled: false,
        })
    }

    /// This image with the levels `make` gives from its own (given with its width and height).
    pub(crate) fn map_values(&self, make: impl FnOnce(&[f32], usize, usize) -> Vec<f32>) -> Grey {
        let made = Grey::new(self.width, self.height, make(&self.values, self.width, self.height));
        made.map_or_else(|| self.clone(), |g| Grey { tiled: self.tiled, ..g })
    }

    /// Whether the image starts again past each edge ([`Grey::smoothed`] with `tiled`).
    #[must_use]
    pub fn is_tiled(&self) -> bool {
        self.tiled
    }

    #[must_use]
    pub fn width(&self) -> usize {
        self.width
    }

    #[must_use]
    pub fn height(&self) -> usize {
        self.height
    }

    /// The level of pixel `(x, y)`; dark past the edge, or the image again when tiled.
    fn pixel(&self, x: i64, y: i64) -> f32 {
        let (x, y) = if self.tiled { (x.rem_euclid(self.width as i64), y.rem_euclid(self.height as i64)) } else { (x, y) };
        if x < 0 || y < 0 {
            return 0.0;
        }
        let (x, y) = (x as usize, y as usize);
        if x >= self.width || y >= self.height {
            return 0.0;
        }
        self.values.get(y * self.width + x).copied().unwrap_or(0.0)
    }

    /// The level at `(x, y)` in pixels (pixel `(i, j)`'s centre at `(i + 0.5, j + 0.5)`, y down),
    /// bilinear between pixel centres; dark past the edge, or the image again when tiled.
    #[must_use]
    pub fn at(&self, x: f64, y: f64) -> f64 {
        if !(x.is_finite() && y.is_finite()) {
            return 0.0;
        }
        // A tile's point, in the tile at the origin (whose pixels' neighbours wrap round).
        let (x, y) = if self.tiled { (x.rem_euclid(self.width as f64), y.rem_euclid(self.height as f64)) } else { (x, y) };
        let (fx, fy) = (x - 0.5, y - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let limit = (self.width.max(self.height) as f64) + 2.0;
        if x0 < -2.0 || y0 < -2.0 || x0 > limit || y0 > limit {
            return 0.0;
        }
        let (i, j) = (x0 as i64, y0 as i64);
        let p = |a: i64, b: i64| f64::from(self.pixel(a, b));
        let top = p(i, j) * (1.0 - tx) + p(i + 1, j) * tx;
        let bottom = p(i, j + 1) * (1.0 - tx) + p(i + 1, j + 1) * tx;
        top * (1.0 - ty) + bottom * ty
    }

    /// The image as triangles about `cell` pixels long can follow: averaged over squares of about
    /// half a cell, then softened by a [1 2 1] tent each way until a step is spread over about a
    /// cell on each side of it; the image's own edge, dark past it, as well. A step sharper than that is cut by the
    /// triangles wherever their corners happen to fall, and comes out as spikes; spread over two
    /// triangles, it is a slope they follow. This image itself when a triangle is shorter than a
    /// pixel.
    ///
    /// `tiled`: the image starts again past each edge, and the smoothing runs on round as the
    /// tiles do. Its pixels are then a whole number on each side, so a tile is a whole number of
    /// them and the tiles meet without a shift: each is a little narrower or wider than square,
    /// by at most half a pixel over the side.
    #[must_use]
    pub fn smoothed(&self, cell: f64, tiled: bool) -> Smoothed<'_> {
        let (w, h) = (self.width, self.height);
        let as_it_is = || {
            let image = if tiled == self.tiled { Cow::Borrowed(self) } else { Cow::Owned(Grey { tiled, ..self.clone() }) };
            Smoothed { image, step: [1.0, 1.0], margin: 0, cover: [vec![1.0; w], vec![1.0; h]] }
        };
        if !(cell.is_finite() && cell >= 1.0) {
            return as_it_is();
        }
        let side = ((cell / 2.0).floor() as usize).clamp(1, w.max(h));
        // Each tent spreads a step by one pixel of the smoothed image each way: past the image's
        // edge too, into a margin as wide.
        let passes = ((cell / side as f64).ceil() as usize).clamp(1, 8);
        let margin = if tiled { 0 } else { passes };
        let whole = |n: usize| ((n as f64 / side as f64).round() as usize).max(1);
        let (iw, ih) = if tiled { (whole(w), whole(h)) } else { (w.div_ceil(side), h.div_ceil(side)) };
        let (nw, nh) = (iw + 2 * margin, ih + 2 * margin);
        // The smoothed pixel a pixel falls in: squares of `side`, or (tiled) the whole number of
        // them each way, spread evenly.
        let cell_of = |i: usize, n: usize, len: usize| if tiled { i * n / len } else { i / side + margin };
        let mut sums = vec![0.0f64; nw * nh];
        let mut counts = vec![0u32; nw * nh];
        for y in 0..h {
            for x in 0..w {
                let k = cell_of(y, ih, h) * nw + cell_of(x, iw, w);
                if let (Some(s), Some(c)) = (sums.get_mut(k), counts.get_mut(k)) {
                    *s += f64::from(self.values.get(y * w + x).copied().unwrap_or(0.0));
                    *c += 1;
                }
            }
        }
        let mut values: Vec<f32> = sums.iter().zip(&counts).map(|(s, &c)| if c > 0 { (s / f64::from(c)) as f32 } else { 0.0 }).collect();
        for (step, len, lines) in std::iter::repeat_n([(1usize, nw, nh), (nw, nh, nw)], passes).flatten() {
            let start = |line: usize| if step == 1 { line * nw } else { line };
            let before = values.clone();
            for line in 0..lines {
                for i in 0..len {
                    let at = |j: Option<usize>| j.filter(|&j| j < len).and_then(|j| before.get(start(line) + j * step)).copied().unwrap_or(0.0);
                    let (left, right) = if tiled { (Some((i + len - 1) % len), Some((i + 1) % len)) } else { (i.checked_sub(1), Some(i + 1)) };
                    if let Some(v) = values.get_mut(start(line) + i * step) {
                        *v = (at(left) + 2.0 * at(Some(i)) + at(right)) / 4.0;
                    }
                }
            }
        }
        // An image light all over, smoothed alike, one way at a time.
        let cover = [iw, ih].map(|n| {
            let mut share = [vec![0.0; margin], vec![1.0; n], vec![0.0; margin]].concat();
            for _ in 0..if tiled { 0 } else { passes } {
                let before = share.clone();
                let at = |i: Option<usize>| i.and_then(|i| before.get(i)).copied().unwrap_or(0.0);
                for (i, s) in share.iter_mut().enumerate() {
                    *s = (at(i.checked_sub(1)) + 2.0 * at(Some(i)) + at(Some(i + 1))) / 4.0;
                }
            }
            share
        });
        match Grey::new(nw, nh, values) {
            Some(g) => Smoothed { image: Cow::Owned(Grey { tiled, ..g }), step: [w as f64 / iw as f64, h as f64 / ih as f64], margin, cover },
            None => as_it_is(),
        }
    }

    /// Each pixel's distance (in pixels, row by row from the top) to the nearest pixel whose level
    /// differs from one of its four neighbours (dark past the edge): where the relief has a slope.
    /// With `cover` (a [`Smoothed`]'s), where the image's edge fades is one too: an image raised
    /// there whatever its level has a wall all round. Tiled, the neighbours and the distances run
    /// on round into the next tile. `None` for an image with no slope.
    #[must_use]
    pub fn detail_distance(&self, cover: Option<&[Vec<f64>; 2]>) -> Option<Vec<f32>> {
        let (w, h) = (self.width, self.height);
        // A pixel's cover is its column's times its row's: it changes from a neighbour's where
        // theirs do.
        let fades = |share: &[f64], i: usize| {
            let at = |i: Option<usize>| i.and_then(|i| share.get(i)).copied().unwrap_or(0.0);
            let here = at(Some(i));
            [at(i.checked_sub(1)), at(Some(i + 1))].iter().any(|v| (v - here).abs() > f64::from(SAME))
        };
        let edges = cover.filter(|_| !self.tiled).map(|[across, down]| {
            let of = |share: &Vec<f64>| (0..share.len()).map(|i| (share.get(i).copied().unwrap_or(0.0) > 0.0, fades(share, i))).collect::<Vec<_>>();
            [of(across), of(down)]
        });
        let on_edge = |x: usize, y: usize| {
            edges.as_ref().is_some_and(|[across, down]| match (across.get(x), down.get(y)) {
                (Some(&(in_x, fades_x)), Some(&(in_y, fades_y))) => (fades_x && in_y) || (fades_y && in_x),
                _ => false,
            })
        };
        let far = (w + h) as f32 * 2.0;
        let mut d = vec![far; w * h];
        let mut any = false;
        for y in 0..h {
            for x in 0..w {
                let (xi, yi) = (x as i64, y as i64);
                let v = self.pixel(xi, yi);
                let differs = on_edge(x, y)
                    || [(xi - 1, yi), (xi + 1, yi), (xi, yi - 1), (xi, yi + 1)].iter().any(|&(a, b)| (self.pixel(a, b) - v).abs() > SAME);
                if differs {
                    if let Some(c) = d.get_mut(y * w + x) {
                        *c = 0.0;
                    }
                    any = true;
                }
            }
        }
        if !any {
            return None;
        }
        // Two passes of the 3-4 chamfer distance, in pixel units (within 8 % of the true distance).
        let (a, b) = (1.0f32, 4.0f32 / 3.0);
        let tiled = self.tiled;
        let get = |d: &[f32], x: i64, y: i64| -> f32 {
            let (x, y) = if tiled { (x.rem_euclid(w as i64), y.rem_euclid(h as i64)) } else { (x, y) };
            if x < 0 || y < 0 || x as usize >= w || y as usize >= h {
                return far;
            }
            d.get(y as usize * w + x as usize).copied().unwrap_or(far)
        };
        // Tiled, a distance that runs on round over an edge reaches the far side only on the next
        // round; the nearest slope is less than a tile away, so a distance crosses each edge at
        // most once, and a third round is spare.
        for _ in 0..if tiled { 3 } else { 1 } {
            Self::chamfer(&mut d, w, h, a, b, &get);
        }
        Some(d)
    }

    /// One forward and one backward pass of the chamfer distance over `d` (`w` × `h`).
    fn chamfer(d: &mut [f32], w: usize, h: usize, a: f32, b: f32, get: &impl Fn(&[f32], i64, i64) -> f32) {
        for y in 0..h as i64 {
            for x in 0..w as i64 {
                let m = get(d, x, y).min(get(d, x - 1, y) + a).min(get(d, x, y - 1) + a).min(get(d, x - 1, y - 1) + b).min(get(d, x + 1, y - 1) + b);
                if let Some(c) = d.get_mut(y as usize * w + x as usize) {
                    *c = m;
                }
            }
        }
        for y in (0..h as i64).rev() {
            for x in (0..w as i64).rev() {
                let m = get(d, x, y).min(get(d, x + 1, y) + a).min(get(d, x, y + 1) + a).min(get(d, x + 1, y + 1) + b).min(get(d, x - 1, y + 1) + b);
                if let Some(c) = d.get_mut(y as usize * w + x as usize) {
                    *c = m;
                }
            }
        }
    }
}
