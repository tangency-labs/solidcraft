//! A drawing's image file on paper (W38e, #5425): a PNG or JPEG decoded once, then stretched over
//! its paper rectangle onto whatever pixel grid a writer asks for (`solidcraft_geom::paper::Pictures`).
//!
//! - Only PNG and JPEG, told by their bytes, and only whole files. The size is read from the
//!   header and refused over [`MAX_IMAGE_PIXELS`] before anything is decoded.
//! - An EXIF orientation is applied, so a photo stands as every viewer shows it. Colour profiles
//!   are not read: the pixels are taken as sRGB, as browsers take an untagged image.
//! - Each pixel of the grid is the average of the image under the part of that pixel inside the
//!   rectangle (a box filter), in linear light with alpha premultiplied: a shrunk logo keeps its
//!   edges and gains no dark fringe. Pixels of the grid wholly outside the rectangle (a picture's
//!   own grid rounds outward) are transparent.

use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageReader};
use solidcraft_color::srgb::{decode8, encode8};
use solidcraft_geom::Aabb2;
use solidcraft_geom::paper::MAX_IMAGE_PIXELS;
use solidcraft_geom::pixel_grid::{GridWindow, PixelGrid};

use crate::texture_input::is_whole;

#[cfg(test)]
#[path = "sheet_image_tests.rs"]
mod tests;

/// An image file's pixels: straight-alpha sRGB RGBA, top row first.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// The texels a pixel covers on one axis. Only the two ends can have fractional weights.
/// Sum in texel order once per span: using just the difference of the ends can change alpha rounding.
struct Span {
    texels: std::ops::Range<usize>,
    head: f64,
    tail: f64,
    total: f64,
}

impl Span {
    fn weights(&self) -> impl Iterator<Item = f64> {
        self.texels.clone().map(|i| {
            if i == self.texels.start {
                self.head
            } else if i + 1 == self.texels.end {
                self.tail
            } else {
                1.0
            }
        })
    }
}

// One shared set of transfer values, independent of the image and its placement.
struct Colours {
    linear: [f64; 256],
    alpha: [f64; 256],
    codes: [u8; STEPS],
    edges: [f64; 256],
}

// One bin is narrower than even the closest two sRGB half-code boundaries
// (1 / (255 * 12.92) in the linear segment). Include a guard on both sides.
const STEPS: usize = 4096;
const GUARD: f64 = 1e-9;
static COLOURS: std::sync::LazyLock<Colours> = std::sync::LazyLock::new(|| {
    let edges = std::array::from_fn(|i| if i == 255 { 2.0 } else { solidcraft_color::srgb::decode((i as f64 + 0.5) / 255.0) });
    let mut code = 0u8;
    let codes = std::array::from_fn(|i| {
        let low = i as f64 / STEPS as f64;
        if edges[usize::from(code)] + GUARD < low {
            code = code.saturating_add(1);
        }
        code
    });
    Colours { linear: std::array::from_fn(|i| decode8(i as u8)), alpha: std::array::from_fn(|i| i as f64 / 255.0), codes, edges }
});

impl Colours {
    // Each bin has at most one boundary to check. The original transfer function
    // decides ties and near ties, including those close to the bin's left edge.
    fn encode(&self, value: f64) -> u8 {
        let i = usize::from((value * STEPS as f64) as u16);
        let Some(&code) = self.codes.get(i) else { return encode8(value) };
        let edge = self.edges[usize::from(code)];
        if (value - edge).abs() <= GUARD { encode8(value) } else { code.saturating_add(u8::from(value > edge)) }
    }
}

impl SheetImage {
    /// The image in `bytes`, decoded; an error, never a panic, for anything that isn't a whole
    /// PNG or JPEG of at most [`MAX_IMAGE_PIXELS`].
    pub fn decode(bytes: &[u8]) -> Result<SheetImage, String> {
        let Some(format) = image::guess_format(bytes).ok().filter(|f| is_whole(bytes, *f)) else {
            return Err("not a whole PNG or JPEG file".into());
        };
        let decoded = std::panic::catch_unwind(|| {
            let mut decoder = ImageReader::with_format(Cursor::new(bytes), format).into_decoder().map_err(|e| e.to_string())?;
            let (width, height) = decoder.dimensions();
            if u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS {
                return Err(format!("an image of {width} × {height} pixels: at most {} megapixels", MAX_IMAGE_PIXELS / 1_000_000));
            }
            // A 16-bit file takes twice what its pixels do here.
            if decoder.total_bytes() > MAX_IMAGE_PIXELS * 4 {
                return Err(format!("an image of {width} × {height} pixels takes over {} MB to decode", MAX_IMAGE_PIXELS * 4 / 1_000_000));
            }
            let orientation = decoder.orientation().map_err(|e| e.to_string())?;
            let mut image = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
            image.apply_orientation(orientation);
            let rgba = image.into_rgba8();
            Ok(SheetImage { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
        });
        decoded.unwrap_or_else(|_| Err("the image decoder failed".into()))
    }

    /// Columns and rows.
    pub fn size(&self) -> [u32; 2] {
        [self.width, self.height]
    }

    /// The image stretched over `rect` (paper millimetres), for `window` of `grid`: straight-alpha
    /// sRGB RGBA, top row first, exactly the window's size.
    pub fn rows(&self, rect: Aabb2, grid: &PixelGrid, window: GridWindow) -> Result<Vec<u8>, String> {
        let size = rect.size();
        if !rect.min.is_finite() || !size.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
            return Err("an image needs a finite rectangle of some size".into());
        }
        if window.x0 >= window.x1 || window.y0 >= window.y1 || window.x1 > grid.width || window.y1 > grid.height {
            return Err("a window outside its grid".into());
        }
        let columns: Vec<Span> = (window.x0..window.x1)
            .map(|i| {
                let (a, b) = grid.column(i);
                span(a - rect.min.x, b - rect.min.x, size.x, self.width)
            })
            .collect();
        let mut out = Vec::with_capacity(columns.len() * (window.y1 - window.y0) as usize * 4);
        // Rows run top-down in both the grid and the image. Keep only this row's span.
        // Short mixed footprints can be accumulated directly in one pass.
        let small = columns.iter().all(|c| matches!(c.texels.len(), 2..=4));
        let mut previous: Option<Span> = None;
        let row_bytes = columns.len() * 4;
        // Do not scan an entire off-screen row for a small crop.
        let full_width = columns.first().is_some_and(|c| c.texels.start == 0 && c.total > 0.0)
            && columns.last().is_some_and(|c| c.texels.end == self.width as usize);
        for r in window.y0..window.y1 {
            let (low, high) = grid.row(r);
            let row = span(rect.max.y - high, rect.max.y - low, size.y, self.height);
            // Repeated source strips (e.g. hatching) need filtering only once. The
            // horizontal map is fixed within this call. Compare the vertical weights
            // and every source byte, including the final fractional row.
            let repeated = previous.as_ref().is_some_and(|last| full_width && self.same_strip(last, &row));

            if repeated {
                out.extend_from_within(out.len() - row_bytes..);
            } else if small && matches!(row.texels.len(), 2..=4) && self.varied(&columns, &row) {
                self.filter_strip(&columns, &row, &mut out);
            } else {
                for column in &columns {
                    out.extend_from_slice(&self.average(column, &row));
                }
            }
            previous = Some(row);
        }
        Ok(out)
    }

    fn varied(&self, columns: &[Span], row: &Span) -> bool {
        let pixels = self.rgba.as_chunks::<4>().0;
        let start = row.texels.start * self.width as usize;
        // A short probe decides only which implementation to run. A flat or
        // sparsely inked strip can still benefit from the solid-colour shortcut.
        let mut changes = 0;
        let mut count = 0;
        for column in columns.iter().step_by(columns.len().div_ceil(32).max(1)) {
            let key = start + column.texels.start;
            count += 1;
            if let Some([left, right]) = pixels.get(key..key + 2) {
                changes += usize::from(left != right && (left[3] != 0 || right[3] != 0));
            }
        }
        changes > count / 2
    }

    /// Avoid testing an entire mixed footprint for a constant colour and then
    /// reading it again. Only the end weights can differ from one. Process each
    /// source row in the original order, including the alpha multiplication before
    /// the area weight. A different grouping could round the alpha differently.
    fn filter_strip(&self, columns: &[Span], row: &Span, out: &mut Vec<u8>) {
        let colours = &*COLOURS;
        let pixels = self.rgba.as_chunks::<4>().0;
        let width = self.width as usize;
        let start = row.texels.start * width;
        let strip = pixels.get(start..row.texels.end * width).unwrap_or_default();
        for col in columns {
            let mut sum = [0.0; 4];
            let mut add = |[r, g, b, a]: [u8; 4], w: f64| {
                let alpha = colours.alpha[usize::from(a)];
                let linear = |c: u8| colours.linear[usize::from(c)] * alpha;
                let channels = [linear(r), linear(g), linear(b), alpha];
                for i in 0..4 {
                    sum[i] += channels[i] * w;
                }
            };
            for (line, wy) in strip.chunks_exact(width).zip(row.weights()) {
                match line.get(col.texels.clone()).unwrap_or_default() {
                    [a, b] => {
                        add(*a, col.head * wy);
                        add(*b, col.tail * wy);
                    }
                    [a, b, c] => {
                        add(*a, col.head * wy);
                        add(*b, wy);
                        add(*c, col.tail * wy);
                    }
                    [a, b, c, d] => {
                        add(*a, col.head * wy);
                        add(*b, wy);
                        add(*c, wy);
                        add(*d, col.tail * wy);
                    }
                    other => {
                        for (&pixel, wx) in other.iter().zip(col.weights()) {
                            add(pixel, wx * wy);
                        }
                    }
                }
            }
            let total = col.total * row.total;
            let colour = |s: f64| colours.encode(s / sum[3]);
            let result =
                if sum[3] <= 0.0 { [0; 4] } else { [colour(sum[0]), colour(sum[1]), colour(sum[2]), (sum[3] / total * 255.0).round() as u8] };
            out.extend_from_slice(&result);
        }
    }

    fn same_strip(&self, a: &Span, b: &Span) -> bool {
        if a.texels.len() != b.texels.len() || a.head != b.head || a.tail != b.tail {
            return false;
        }
        let stride = self.width as usize * 4;
        let strip = |s: &Span| self.rgba.get(s.texels.start * stride..s.texels.end * stride);
        strip(a).is_some_and(|bytes| Some(bytes) == strip(b))
    }

    /// The premultiplied, linear-light average of the texels `column` and `row` cover.
    fn average(&self, column: &Span, row: &Span) -> [u8; 4] {
        let total = column.total * row.total;
        if total <= 0.0 {
            return [0; 4];
        }
        let pixels = self.rgba.as_chunks::<4>().0;
        let strip = |y: usize| {
            let start = y * self.width as usize;
            pixels.get(start + column.texels.start..start + column.texels.end).unwrap_or_default()
        };
        // Flat areas of a drawing need no colour conversion. Check every covered texel,
        // including both fractional edges. Invisible paint contributes no hidden RGB.
        if let Some(&first) = strip(row.texels.start).first() {
            if first[3] == 0 {
                if row.texels.clone().all(|y| strip(y).iter().all(|p| p[3] == 0)) {
                    return [0; 4];
                }
            } else if row.texels.clone().all(|y| strip(y).iter().all(|p| *p == first)) {
                return first;
            }
        }
        let colours = &*COLOURS;
        let mut sum = [0.0; 4];
        for (y, wy) in row.texels.clone().zip(row.weights()) {
            for (&[r, g, b, a], wx) in strip(y).iter().zip(column.weights()) {
                if a == 0 {
                    continue;
                }
                let w = wx * wy;
                // Paper white contributes precisely the coverage to all four sums.
                if [r, g, b, a] == [255; 4] {
                    for s in &mut sum {
                        *s += w;
                    }
                    continue;
                }
                let alpha = colours.alpha[usize::from(a)];
                // Keep the original order of both the products and the additions.
                let [red, green, blue] = [r, g, b].map(|c| colours.linear[usize::from(c)]);
                for (s, channel) in sum.iter_mut().zip([red, green, blue, 1.0]) {
                    *s += channel * alpha * w;
                }
            }
        }
        if sum[3] <= 0.0 {
            return [0; 4];
        }
        let colour = |s: f64| colours.encode(s / sum[3]);
        [colour(sum[0]), colour(sum[1]), colour(sum[2]), (sum[3] / total * 255.0).round() as u8]
    }
}

/// The texels of a side `texels` long that `[a, b)` covers, where `a` and `b` are millimetres
/// from the start of a side `side` millimetres long.
fn span(a: f64, b: f64, side: f64, texels: u32) -> Span {
    let n = f64::from(texels);
    let (a, b) = ((a / side * n).clamp(0.0, n), (b / side * n).clamp(0.0, n));
    if b - a <= 1e-9 {
        return Span { texels: 0..0, head: 0.0, tail: 0.0, total: 0.0 };
    }
    let (first, end) = (a.floor() as usize, b.ceil() as usize);
    let head = b.min(first as f64 + 1.0) - a;
    let tail = b - (end as f64 - 1.0);
    let mut span = Span { texels: first..end, head, tail, total: 0.0 };
    span.total = span.weights().sum();
    span
}
