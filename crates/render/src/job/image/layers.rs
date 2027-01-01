//! Transparent surfaces in depth order at each sample.
//!
//! The glass pass paints triangles back to front by their middles. That is the order of depth
//! everywhere except where surfaces cross, touch or overlap unevenly, so it is painted first and
//! each sample notes whether a layer came that isn't nearer than the one before. Only those samples
//! are then drawn again: their layers are kept, sorted by depth and blended onto what was there
//! before any glass. The others keep the painted result, to the bit.
//!
//! Memory is bounded whatever the size of the tile: it is worked through in bands of whole rows of
//! about [`BAND_SAMPLES`] samples, and a band's crossed samples in batches of at most
//! [`MAX_FRAGMENTS`] layers. So is the work: a second pass over the glass of each band that needs
//! one, and for each batch after the first another look at every glass triangle; two batches in a row
//! hold over [`MAX_FRAGMENTS`] layers. A sample with more than [`MAX_LAYERS`] layers stays in the
//! order of triangle middles. Nothing here depends on how a picture is cut into tiles.

use super::{PixelWindow, Raster, Result, Stage, invalid};
use crate::job::{ErrorCode, JobError};

/// The samples of a band, or one row's if a row has more.
pub(super) const BAND_SAMPLES: usize = 1 << 18;
/// The layers kept at a time.
pub(super) const MAX_FRAGMENTS: usize = 1 << 18;
/// The most layers of one sample put in depth order.
pub(super) const MAX_LAYERS: u16 = 1024;

/// What the glass pass notes about a sample.
#[derive(Clone, Copy)]
struct Sample {
    /// The depth of the layer painted last.
    last: f32,
    /// What was there before the first.
    under: [u8; 4],
    /// Where its next layer is kept.
    next: u32,
    layers: u16,
    /// A layer came that isn't nearer than the one before.
    crossed: bool,
}

impl Sample {
    const EMPTY: Self = Self { last: f32::INFINITY, under: [0; 4], next: 0, layers: 0, crossed: false };

    /// Whether its layers are put in depth order.
    fn sorted(&self) -> bool {
        self.crossed && self.layers <= MAX_LAYERS
    }
}

/// One layer over one sample.
#[derive(Clone, Copy, Default)]
pub(super) struct Fragment {
    pub depth: f32,
    /// Its shaded colour, linear.
    pub colour: [f32; 3],
    pub opacity: f32,
    /// Its assigned colour.
    pub assigned: [u8; 3],
}

impl Fragment {
    /// Back to front. At one depth the more opaque layer lies behind, then the one with more red,
    /// green and blue assigned to it, then the brighter one: nothing about the order of bodies or
    /// triangles. Layers still equal look the same.
    fn compare(&self, other: &Self) -> std::cmp::Ordering {
        let ([r0, g0, b0], [r1, g1, b1]) = (other.colour, self.colour);
        other
            .depth
            .total_cmp(&self.depth)
            .then_with(|| other.opacity.total_cmp(&self.opacity))
            .then_with(|| other.assigned.cmp(&self.assigned))
            .then_with(|| r0.total_cmp(&r1))
            .then_with(|| g0.total_cmp(&g1))
            .then_with(|| b0.total_cmp(&b1))
    }
}

/// The band of a tile whose glass is being drawn.
#[derive(Default)]
pub(super) struct Layers {
    /// Its rows on the whole canvas, inclusive.
    pub rows: [usize; 2],
    /// One for each of its samples; none when there is only one glass triangle to draw.
    samples: Vec<Sample>,
    /// Some sample needs its layers put in order.
    crossed: bool,
    fragments: Vec<Fragment>,
    /// The samples whose layers are kept: from the first up to before the second.
    batch: [usize; 2],
    cursor: usize,
    /// Kept layers already blended.
    blended: usize,
}

impl Layers {
    /// The rows of the batch on the whole canvas, inclusive.
    pub fn batch_rows(&self, width: usize) -> [usize; 2] {
        let [from, to] = self.batch;
        [self.rows[0] + from / width, self.rows[0] + to.saturating_sub(1) / width]
    }

    /// Notes a layer about to be painted over `under` at a sample of the band.
    pub fn paint(&mut self, sample: usize, depth: f32, under: [u8; 4]) -> Result<()> {
        if self.samples.is_empty() {
            return Ok(());
        }
        let sample = self.samples.get_mut(sample).ok_or_else(|| invalid("missing transparent sample"))?;
        if sample.layers == 0 {
            sample.under = under;
        } else if depth >= sample.last {
            sample.crossed = true;
            self.crossed = true;
        }
        sample.last = depth;
        sample.layers = sample.layers.saturating_add(1);
        Ok(())
    }

    /// Whether the batch keeps the layers of a sample of the band.
    pub fn keeps(&self, sample: usize) -> bool {
        (self.batch[0]..self.batch[1]).contains(&sample) && self.samples.get(sample).is_some_and(Sample::sorted)
    }

    pub fn keep(&mut self, sample: usize, fragment: Fragment) -> Result<()> {
        let sample = self.samples.get_mut(sample).ok_or_else(|| invalid("missing transparent sample"))?;
        *self.fragments.get_mut(sample.next as usize).ok_or_else(|| invalid("missing transparent layer"))? = fragment;
        sample.next += 1;
        Ok(())
    }
}

/// The rows of a band in a tile `width` samples wide.
fn band_rows(width: usize) -> usize {
    (BAND_SAMPLES / width.max(1)).max(1)
}

/// The layers kept at a time in a band of `samples`, with `glass` triangles in the scene.
fn kept(samples: usize, glass: usize) -> usize {
    samples.saturating_mul(glass.min(usize::from(MAX_LAYERS))).min(MAX_FRAGMENTS)
}

/// The most bytes [`Layers`] take for a picture with `glass` transparent triangles.
pub(super) fn bytes(tiles: &[PixelWindow], ss: usize, glass: usize) -> u64 {
    if glass < 2 {
        return 0;
    }
    let samples = tiles.iter().map(|t| (t.width() * ss) * band_rows(t.width() * ss).min(t.height() * ss)).max().unwrap_or(0);
    (samples * std::mem::size_of::<Sample>() + kept(samples, glass) * std::mem::size_of::<Fragment>()) as u64
}

fn room<T>(list: &mut Vec<T>, count: usize) -> Result<()> {
    list.try_reserve_exact(count.saturating_sub(list.len()))
        .map_err(|_| JobError::new(ErrorCode::AllocationFailed, "could not reserve render work memory"))
}

impl Raster {
    /// Starts the band of the tile's glass whose first row is `first`, or what follows the last.
    pub(super) fn start_band(&mut self, first: usize) -> Result<()> {
        let window = self.window()?;
        let (width, end) = (window.width() * self.ss, window.y1 as usize * self.ss);
        self.draw = 0;
        self.layers.samples.clear();
        self.layers.crossed = false;
        if first >= end || self.glass.is_empty() {
            self.stage = Stage::Downsample;
        } else if self.glass.len() == 1 {
            self.layers.rows = [first, end - 1];
            self.stage = Stage::Glass;
        } else {
            self.layers.rows = [first, (first + band_rows(width)).min(end) - 1];
            self.stage = Stage::Band;
        }
        Ok(())
    }

    /// Up to `budget` samples of the band made ready, a unit each; the units used.
    pub(super) fn band_run(&mut self, budget: usize) -> Result<usize> {
        let width = self.window()?.width() * self.ss;
        let layers = &mut self.layers;
        let samples = (layers.rows[1] + 1 - layers.rows[0]) * width;
        if layers.samples.is_empty() {
            room(&mut layers.samples, samples)?;
        }
        let left = (samples - layers.samples.len()).min(budget);
        layers.samples.resize(layers.samples.len() + left, Sample::EMPTY);
        if layers.samples.len() == samples {
            self.stage = Stage::Glass;
        }
        Ok(left.max(1))
    }

    /// The glass of the band is painted: puts its crossed samples in order, if there are any.
    pub(super) fn band_painted(&mut self) -> Result<()> {
        if !self.layers.crossed {
            return self.start_band(self.layers.rows[1] + 1);
        }
        room(&mut self.layers.fragments, kept(self.layers.samples.len(), self.glass.len()))?;
        self.start_batch(0);
        Ok(())
    }

    fn start_batch(&mut self, first: usize) {
        self.layers.fragments.clear();
        self.layers.batch = [first; 2];
        self.layers.cursor = first;
        self.stage = Stage::Batch;
    }

    /// Up to `budget` samples of the band looked at for the next batch, a unit each; the units used.
    pub(super) fn batch_run(&mut self, budget: usize) -> Result<usize> {
        let layers = &mut self.layers;
        for used in 1..=budget {
            let count = layers.fragments.len();
            let Some(sample) = layers.samples.get_mut(layers.cursor) else {
                if count == 0 {
                    self.start_band(self.layers.rows[1] + 1)?;
                } else {
                    self.stage = Stage::Layers;
                    self.draw = 0;
                }
                return Ok(used);
            };
            if sample.sorted() {
                let end = count + usize::from(sample.layers);
                if end > MAX_FRAGMENTS {
                    self.stage = Stage::Layers;
                    self.draw = 0;
                    return Ok(used);
                }
                sample.next = count as u32;
                layers.fragments.resize(end, Fragment::default());
                if count == 0 {
                    layers.batch[0] = layers.cursor;
                }
                layers.batch[1] = layers.cursor + 1;
            }
            layers.cursor += 1;
        }
        Ok(budget)
    }

    /// The batch's layers are all kept: blends them.
    pub(super) fn batch_kept(&mut self) {
        self.layers.cursor = self.layers.batch[0];
        self.layers.blended = 0;
        self.stage = Stage::Blend;
    }

    /// The batch's samples blended until `budget` is used up, a unit each and one for each layer; the units used.
    pub(super) fn blend_run(&mut self, budget: usize) -> Result<usize> {
        let window = self.window()?;
        let canvas = (self.layers.rows[0] - window.y0 as usize * self.ss) * window.width() * self.ss;
        let layers = &mut self.layers;
        let mut used = 0;
        while used < budget {
            used += 1;
            if layers.cursor >= layers.batch[1] {
                let next = layers.batch[1];
                self.start_batch(next);
                break;
            }
            let sample = layers.samples.get(layers.cursor).ok_or_else(|| invalid("missing transparent sample"))?;
            if sample.sorted() {
                let end = layers.blended + usize::from(sample.layers);
                // Both passes walk the same triangles, so each place is filled.
                if sample.next as usize != end {
                    return Err(invalid("missing transparent layer"));
                }
                let fragments = layers.fragments.get_mut(layers.blended..end).ok_or_else(|| invalid("missing transparent layer"))?;
                fragments.sort_unstable_by(Fragment::compare);
                let mut pixel = sample.under;
                for fragment in fragments.iter() {
                    super::blend(&mut pixel, fragment.colour.map(f64::from), f64::from(fragment.opacity));
                }
                *self.pixels.get_mut(canvas + layers.cursor).ok_or_else(|| invalid("missing colour pixel"))? = pixel;
                layers.blended = end;
                used += usize::from(sample.layers);
            }
            layers.cursor += 1;
        }
        Ok(used)
    }
}
