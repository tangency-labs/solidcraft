//! Display-linear channel sampling, radial distortion and chromatic shift.
use super::{PhotographicState, invalid};
use crate::job::Result;

impl PhotographicState {
    fn sample_channel(&self, x: f64, y: f64, channel: usize) -> Result<f64> {
        let x = x.clamp(0.0, (self.width - 1) as f64);
        let y = y.clamp(0.0, (self.height - 1) as f64);
        let a = x.floor() as usize;
        let b = y.floor() as usize;
        let dx = x - a as f64;
        let dy = y - b as f64;
        let mut values = [0.0; 4];
        for (i, (px, py)) in
            [(a, b), ((a + 1).min(self.width - 1), b), (a, (b + 1).min(self.height - 1)), ((a + 1).min(self.width - 1), (b + 1).min(self.height - 1))]
                .into_iter()
                .enumerate()
        {
            let offset = (py * self.width + px) * 4;
            if self.source.get(offset + 3).copied() != Some(255) {
                return Err(invalid("photographic effects require opaque output; alpha is never silently flattened"));
            }
            let byte = self.source.get(offset + channel).ok_or_else(|| invalid("photographic source bounds mismatch"))?;
            values[i] = self.lookup[usize::from(*byte)];
        }
        Ok((values[0] * (1.0 - dx) + values[1] * dx) * (1.0 - dy) + (values[2] * (1.0 - dx) + values[3] * dx) * dy)
    }

    pub(super) fn mapped(&self, x: f64, y: f64) -> Result<[f64; 3]> {
        let short = self.width.min(self.height) as f64;
        let delta = [(x + 0.5 - self.width as f64 * 0.5) / short * 2.0, (y + 0.5 - self.height as f64 * 0.5) / short * 2.0];
        let r2 = delta[0] * delta[0] + delta[1] * delta[1];
        let factor = 1.0 + self.options.radial_distortion * r2;
        let center =
            [self.width as f64 * 0.5 - 0.5 + delta[0] * factor * short * 0.5, self.height as f64 * 0.5 - 0.5 + delta[1] * factor * short * 0.5];
        let chroma = self.options.chromatic_pixels * r2.min(2.0) * 0.5;
        let mut color = [0.0; 3];
        for (channel, value) in color.iter_mut().enumerate() {
            let shift = match channel {
                0 => chroma,
                2 => -chroma,
                _ => 0.0,
            };
            *value = self.sample_channel(center[0] + delta[0] * shift, center[1] + delta[1] * shift, channel)?;
        }
        Ok(color)
    }
}
