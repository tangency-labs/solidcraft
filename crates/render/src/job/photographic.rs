//! Original bounded image-space lens/artistic operators. Not a ray-traced lens,
//! calibrated sensor, reconstructed optical coating, or volumetric light source.
//! Sampling/interpolation is display-linear; the original EXR never changes.
use super::{CancelToken, ErrorCode, GPU_PATH_LIMITS, JobError, Result};
use flare::Highlight;

mod config;
mod flare;
mod sampling;
#[cfg(test)]
mod tests;

pub use config::{Flare, Photographic};

fn invalid(message: &str) -> JobError {
    JobError::new(ErrorCode::InvalidRequest, message)
}

/// The large bounded highlight/LUT state is fallibly allocated inside the
/// already admitted 16 KiB allowance, not embedded in every host task slot.
pub struct PhotographicTask {
    state: Vec<PhotographicState>,
}

impl PhotographicTask {
    pub fn new(width: u32, height: u32, source: Vec<u8>, linear: Vec<[f32; 4]>, options: Photographic, cancel: CancelToken) -> Result<Self> {
        options.scratch_bytes(width, height)?;
        if std::mem::size_of::<PhotographicState>() > 16_384 {
            return Err(invalid("photographic metadata exceeds its admitted allowance"));
        }
        let mut state = Vec::new();
        state.try_reserve_exact(1).map_err(|_| JobError::new(ErrorCode::AllocationFailed, "photographic state allocation failed"))?;
        if state.capacity() != 1 {
            return Err(invalid("photographic state exceeds bounded capacity"));
        }
        state.push(PhotographicState::new(width, height, source, linear, options, cancel)?);
        Ok(Self { state })
    }

    pub fn step(&mut self, units: usize) -> Result<bool> {
        self.state.first_mut().ok_or_else(|| invalid("missing photographic state"))?.step(units)
    }

    #[cfg(feature = "raytrace-cpu")]
    pub(crate) fn next_step_pixels(&self, units: usize) -> Result<u64> {
        let state = self.state.first().ok_or_else(|| invalid("missing photographic state"))?;
        let remaining = state.width * state.height - if state.ready { state.pixel } else { state.scanned };
        Ok(remaining.min(units.clamp(1, 16384)) as u64)
    }

    pub fn progress(&self) -> (u64, u64) {
        self.state.first().map_or((0, 0), PhotographicState::progress)
    }

    pub fn finish(mut self) -> Result<Vec<u8>> {
        self.state.pop().ok_or_else(|| invalid("missing photographic state"))?.finish()
    }
}

struct PhotographicState {
    width: usize,
    height: usize,
    options: Photographic,
    cancel: CancelToken,
    source: Vec<u8>,
    linear: Vec<[f32; 4]>,
    output: Vec<u8>,
    lookup: [f64; 256],
    tiles: [Highlight; 144],
    highlights: [Highlight; 4],
    source_count: usize,
    scanned: usize,
    pixel: usize,
    ready: bool,
}

impl PhotographicState {
    pub fn new(width: u32, height: u32, source: Vec<u8>, linear: Vec<[f32; 4]>, options: Photographic, cancel: CancelToken) -> Result<Self> {
        options.validate()?;
        cancel.check()?;
        let count = u64::from(width) * u64::from(height);
        if width == 0
            || height == 0
            || u64::from(width) > GPU_PATH_LIMITS.max_dimension
            || u64::from(height) > GPU_PATH_LIMITS.max_dimension
            || count > GPU_PATH_LIMITS.max_pixels
            || usize::try_from(count).ok() != Some(linear.len())
            || linear.len().checked_mul(4) != Some(source.len())
            || !options.active()
        {
            return Err(invalid("photographic stage requires an admitted opaque image, matching source pixels and an active effect"));
        }
        let mut output = Vec::new();
        output.try_reserve_exact(source.len()).map_err(|_| JobError::new(ErrorCode::AllocationFailed, "photographic output allocation failed"))?;
        if output.capacity() != source.len() {
            return Err(invalid("photographic allocation exceeded admitted capacity"));
        }
        let linear = if options.flare.strength > 0.0 { linear } else { Vec::new() };
        let ready = linear.is_empty();
        Ok(Self {
            width: width as usize,
            height: height as usize,
            options,
            cancel,
            source,
            linear,
            output,
            lookup: std::array::from_fn(|i| solidcraft_viewport::surface::srgb8_to_linear(i as u8)),
            tiles: [Highlight::default(); 144],
            highlights: [Highlight::default(); 4],
            source_count: 0,
            scanned: 0,
            pixel: 0,
            ready,
        })
    }

    pub fn step(&mut self, units: usize) -> Result<bool> {
        self.cancel.check()?;
        let budget = units.clamp(1, 16384);
        if !self.ready {
            self.detect(budget)?;
            return Ok(false);
        }
        let count = self.width * self.height;
        let end = self.pixel.saturating_add(budget).min(count);
        for index in self.pixel..end {
            if index % 256 == 0 {
                self.cancel.check()?;
            }
            let x = (index % self.width) as f64;
            let y = (index / self.width) as f64;
            let mut rgb = self.mapped(x, y)?;
            if self.options.soft_focus > 0.0 || self.options.sharpening > 0.0 {
                let mut blur = rgb;
                for (dx, dy) in [(-2.0, 0.0), (2.0, 0.0), (0.0, -2.0), (0.0, 2.0)] {
                    let neighbor = self.mapped(x + dx, y + dy)?;
                    for channel in 0..3 {
                        blur[channel] += neighbor[channel];
                    }
                }
                for channel in 0..3 {
                    blur[channel] /= 5.0;
                    rgb[channel] +=
                        self.options.soft_focus * (blur[channel] - rgb[channel]) + self.options.sharpening * (rgb[channel] - blur[channel]);
                }
            }
            let position = [(x + 0.5) / self.width as f64, (y + 0.5) / self.height as f64];
            let flare = self.flare(position);
            let luminance = (rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722).max(0.0);
            let grain = (random(index as u32 ^ self.options.seed) - 0.5) * self.options.grain * (luminance + 0.03).sqrt();
            for channel in 0..3 {
                let linear = (rgb[channel] + flare[channel] + grain).max(0.0);
                self.output.push(solidcraft_color::srgb::encode8(linear));
            }
            self.output.push(255);
        }
        self.pixel = end;
        self.cancel.check()?;
        Ok(end == count)
    }

    pub fn progress(&self) -> (u64, u64) {
        (self.scanned as u64 + self.pixel as u64, (self.width * self.height * if self.options.flare.strength > 0.0 { 2 } else { 1 }) as u64)
    }

    pub fn finish(self) -> Result<Vec<u8>> {
        if self.pixel != self.width * self.height {
            return Err(invalid("photographic output is incomplete"));
        }
        Ok(self.output)
    }
}

fn random(mut value: u32) -> f64 {
    value = (value ^ (value >> 16)).wrapping_mul(0x7feb352d);
    value = (value ^ (value >> 15)).wrapping_mul(0x846ca68b);
    f64::from((value ^ (value >> 16)) >> 8) / 16777216.0
}
