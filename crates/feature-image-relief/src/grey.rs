//! The image as grey levels: light is 1, dark is 0, a transparent pixel dark. Sampled bilinearly,
//! with everything past the image's edge dark, so a light image stands up from the face at its
//! edge rather than spreading over the face; or, tiled, the image again past each edge.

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

/// An image file's format (`png`) and pixel size, read from its header.
///
/// # Errors
/// [`ReliefError::Image`] for bytes that are not a PNG image, or an image of no pixels or more
/// than [`MAX_PIXELS`].
pub fn image_info(bytes: &[u8]) -> Result<(&'static str, u32, u32), ReliefError> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| ReliefError::Image(e.to_string()))?;
    let format = match reader.format() {
        Some(image::ImageFormat::Png) => "png",
        _ => return Err(ReliefError::Image("not a PNG image".into())),
    };
    let (w, h) = reader.into_dimensions().map_err(|e| ReliefError::Image(e.to_string()))?;
    let pixels = u64::from(w) * u64::from(h);
    if pixels == 0 || pixels > MAX_PIXELS {
        return Err(ReliefError::Image(format!("an image of {w} × {h} pixels; at most 4096 × 4096")));
    }
    Ok((format, w, h))
}

impl Grey {
    /// A PNG image read as grey levels: the luma of its colour, times its alpha.
    ///
    /// # Errors
    /// As [`image_info`].
    pub fn decode(bytes: &[u8]) -> Result<Grey, ReliefError> {
        let (_, w, h) = image_info(bytes)?;
        let decoded = image::load_from_memory(bytes).map_err(|e| ReliefError::Image(e.to_string()))?;
        let la = decoded.to_luma_alpha32f();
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
    /// half a cell, then softened by a [1 2 1] tent each way (dark past the edge) until a step is
    /// spread over about a cell on each side of it. A step sharper than that is cut by the
    /// triangles wherever their corners happen to fall, and comes out as spikes; spread over two
    /// triangles, it is a slope they follow. With the size of its pixels in this image's pixels
    /// (across, down); this image itself, size 1, when a triangle is shorter than a pixel.
    ///
    /// `tiled`: the image starts again past each edge, and the smoothing runs on round as the
    /// tiles do. Its pixels are then a whole number on each side, so a tile is a whole number of
    /// them and the tiles meet without a shift: each is a little narrower or wider than square,
    /// by at most half a pixel over the side.
    #[must_use]
    pub fn smoothed(&self, cell: f64, tiled: bool) -> (std::borrow::Cow<'_, Grey>, [f64; 2]) {
        if !(cell.is_finite() && cell >= 1.0) {
            if tiled != self.tiled {
                return (std::borrow::Cow::Owned(Grey { tiled, ..self.clone() }), [1.0, 1.0]);
            }
            return (std::borrow::Cow::Borrowed(self), [1.0, 1.0]);
        }
        let (w, h) = (self.width, self.height);
        let side = ((cell / 2.0).floor() as usize).clamp(1, w.max(h));
        // Each tent spreads a step by one pixel of the smoothed image each way.
        let passes = ((cell / side as f64).ceil() as usize).clamp(1, 8);
        let whole = |n: usize| ((n as f64 / side as f64).round() as usize).max(1);
        let (nw, nh) = if tiled { (whole(w), whole(h)) } else { (w.div_ceil(side), h.div_ceil(side)) };
        // The smoothed pixel a pixel falls in: squares of `side`, or (tiled) the whole number of
        // them each way, spread evenly.
        let cell_of = |i: usize, n: usize, len: usize| if tiled { i * n / len } else { i / side };
        let mut sums = vec![0.0f64; nw * nh];
        let mut counts = vec![0u32; nw * nh];
        for y in 0..h {
            for x in 0..w {
                let k = cell_of(y, nh, h) * nw + cell_of(x, nw, w);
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
        match Grey::new(nw, nh, values) {
            Some(g) => (std::borrow::Cow::Owned(Grey { tiled, ..g }), [w as f64 / nw as f64, h as f64 / nh as f64]),
            None => (std::borrow::Cow::Borrowed(self), [1.0, 1.0]),
        }
    }

    /// Each pixel's distance (in pixels, row by row from the top) to the nearest pixel whose level
    /// differs from one of its four neighbours (dark past the edge): where the relief has a slope.
    /// Tiled, the neighbours and the distances run on round into the next tile. `None` for an
    /// image of one level everywhere, dark included.
    #[must_use]
    pub fn detail_distance(&self) -> Option<Vec<f32>> {
        let (w, h) = (self.width, self.height);
        let far = (w + h) as f32 * 2.0;
        let mut d = vec![far; w * h];
        let mut any = false;
        for y in 0..h {
            for x in 0..w {
                let (xi, yi) = (x as i64, y as i64);
                let v = self.pixel(xi, yi);
                let differs = [(xi - 1, yi), (xi + 1, yi), (xi, yi - 1), (xi, yi + 1)].iter().any(|&(a, b)| (self.pixel(a, b) - v).abs() > SAME);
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
